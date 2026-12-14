#[cfg(windows)]
use super::*;

#[cfg(all(test, windows))]
#[path = "native_video/video_rotation_1039_source_entry_tests.rs"]
mod video_rotation_1039_source_entry_tests;

#[cfg(all(test, windows))]
pub(crate) mod context_menu_tests;

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NativeVideoToastDelivery {
    Queued,
    NoFullscreenIndex,
    CacheNotVideo,
    NoNativeOutput,
    QueueFull,
    OutputClosed,
}

#[cfg(windows)]
fn native_video_toast_delivery_needs_log(
    result: NativeVideoToastDelivery,
    fullscreen_item_is_video: bool,
) -> bool {
    match result {
        NativeVideoToastDelivery::Queued => false,
        NativeVideoToastDelivery::NoFullscreenIndex => false,
        NativeVideoToastDelivery::CacheNotVideo => fullscreen_item_is_video,
        NativeVideoToastDelivery::NoNativeOutput => fullscreen_item_is_video,
        NativeVideoToastDelivery::QueueFull => fullscreen_item_is_video,
        NativeVideoToastDelivery::OutputClosed => fullscreen_item_is_video,
    }
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NativeVideoTargetAdmission {
    NewInput,
    AcceptedContinuation,
}
use crate::keymap::{
    CommandDisplayRow, CommandScope, FS_VIDEO_ACTIVE_SCOPES, KeyAction, VIDEO_ADJUST_SLOT_ACTIONS,
    VIDEO_SEEK_STRIP_ACTIONS,
};

/// Execution ownership is distinct from the HWND which happened to receive a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VideoKeyActionSurface {
    Native,
    EguiVideo,
    EguiMusic,
}

#[cfg(windows)]
#[derive(Debug)]
pub(crate) struct NativePresentationCloseResult {
    pub(crate) outcome: PresentationEffectsOutcome,
    pub(crate) detached_close_owner: Option<super::DetachedCloseOwner>,
}

#[cfg(windows)]
impl Default for NativePresentationCloseResult {
    fn default() -> Self {
        Self {
            outcome: PresentationEffectsOutcome::DidNotClose,
            detached_close_owner: None,
        }
    }
}

pub(crate) enum VideoKeyActionResult {
    Accepted(crate::ui_fullscreen::FsKeyAction),
    Rejected,
}

#[cfg(test)]
thread_local! {
    static NATIVE_METADATA_FOR_TEST: std::cell::RefCell<Option<crate::video::native_presenter::NativeOverlayMetadata>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(super) fn take_native_metadata_for_test()
-> crate::video::native_presenter::NativeOverlayMetadata {
    NATIVE_METADATA_FOR_TEST.with(|slot| slot.borrow_mut().take().unwrap())
}

#[cfg(windows)]
pub(super) fn native_vst_video_compact(
    vst_available: bool,
    gui_visible: bool,
    compact_pref: bool,
) -> bool {
    vst_available && gui_visible && compact_pref
}
#[cfg(windows)]
use crate::video::seek_strip_thumbs::StripThumbnailRequestTrigger;

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NativeVideoDisplayModeToggle {
    Panorama,
    VideoZoom,
    NoOp,
}

#[cfg(windows)]
fn select_native_video_display_mode_toggle(
    panorama_detected: bool,
    video_zoom_available: bool,
) -> NativeVideoDisplayModeToggle {
    if panorama_detected {
        NativeVideoDisplayModeToggle::Panorama
    } else if video_zoom_available {
        NativeVideoDisplayModeToggle::VideoZoom
    } else {
        NativeVideoDisplayModeToggle::NoOp
    }
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NativeMouseRepeatTiming {
    initial_delay: std::time::Duration,
    interval: std::time::Duration,
}

#[cfg(windows)]
fn native_mouse_repeat_timing_from_system_values(
    keyboard_delay: Option<u32>,
    keyboard_speed: Option<u32>,
) -> NativeMouseRepeatTiming {
    let delay = keyboard_delay.unwrap_or(1).min(3);
    let speed = keyboard_speed.unwrap_or(20).min(31);
    let repeats_per_second = 2.5 + 27.5 * f64::from(speed) / 31.0;
    NativeMouseRepeatTiming {
        initial_delay: std::time::Duration::from_millis(u64::from(delay + 1) * 250),
        interval: std::time::Duration::from_secs_f64(1.0 / repeats_per_second),
    }
}

#[cfg(windows)]
fn sample_native_mouse_repeat_timing() -> NativeMouseRepeatTiming {
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETKEYBOARDDELAY, SPI_GETKEYBOARDSPEED, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
        SystemParametersInfoW,
    };

    fn sample(
        action: windows::Win32::UI::WindowsAndMessaging::SYSTEM_PARAMETERS_INFO_ACTION,
    ) -> Option<u32> {
        let mut value = 0_u32;
        unsafe {
            SystemParametersInfoW(
                action,
                0,
                Some((&mut value as *mut u32).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
            .ok()
            .map(|_| value)
        }
    }

    native_mouse_repeat_timing_from_system_values(
        sample(SPI_GETKEYBOARDDELAY),
        sample(SPI_GETKEYBOARDSPEED),
    )
}

#[cfg(windows)]
#[derive(Clone, Debug)]
struct NativeVideoMouseSeekHold {
    context_id: ViewerContextId,
    fs_idx: usize,
    slot: crate::ring_shortcut::MouseButtonSlot,
    action: crate::ring_shortcut::RingActionId,
    input_owner: crate::video::native_window::NativeVideoMouseInputOwner,
    source_epoch: u64,
    initial_receipt: crate::mouse_seek_debug::NativeVideoInputReceipt,
    next_repeat_at: std::time::Instant,
    repeat_interval: std::time::Duration,
}

#[cfg(windows)]
#[derive(Debug, Default)]
pub(crate) struct NativeVideoMouseSeekHolds {
    back: Option<NativeVideoMouseSeekHold>,
    forward: Option<NativeVideoMouseSeekHold>,
}

#[cfg(windows)]
impl NativeVideoMouseSeekHolds {
    fn slot_mut(
        &mut self,
        slot: crate::ring_shortcut::MouseButtonSlot,
    ) -> Option<&mut Option<NativeVideoMouseSeekHold>> {
        match slot {
            crate::ring_shortcut::MouseButtonSlot::Back => Some(&mut self.back),
            crate::ring_shortcut::MouseButtonSlot::Forward => Some(&mut self.forward),
            crate::ring_shortcut::MouseButtonSlot::Middle => None,
        }
    }

    fn take(
        &mut self,
        slot: crate::ring_shortcut::MouseButtonSlot,
    ) -> Option<NativeVideoMouseSeekHold> {
        self.slot_mut(slot)?.take()
    }

    fn put(&mut self, hold: NativeVideoMouseSeekHold) {
        if let Some(slot) = self.slot_mut(hold.slot) {
            *slot = Some(hold);
        }
    }

    pub(in crate::app) fn clear(&mut self) -> bool {
        let had_any = self.back.take().is_some() | self.forward.take().is_some();
        had_any
    }

    #[cfg(test)]
    pub(in crate::app) fn seed_for_test(
        &mut self,
        context_id: ViewerContextId,
        slot: crate::ring_shortcut::MouseButtonSlot,
    ) {
        let action = match slot {
            crate::ring_shortcut::MouseButtonSlot::Back => {
                crate::ring_shortcut::RingActionId::VideoSeekBackSmall
            }
            crate::ring_shortcut::MouseButtonSlot::Forward => {
                crate::ring_shortcut::RingActionId::VideoSeekForwardSmall
            }
            crate::ring_shortcut::MouseButtonSlot::Middle => return,
        };
        self.put(NativeVideoMouseSeekHold {
            context_id,
            fs_idx: 7,
            slot,
            action,
            input_owner: crate::video::native_window::test_mouse_input_owner(),
            source_epoch: 1,
            initial_receipt: crate::mouse_seek_debug::test_receipt(1),
            next_repeat_at: std::time::Instant::now() + std::time::Duration::from_secs(1),
            repeat_interval: std::time::Duration::from_millis(100),
        });
    }

    #[cfg(test)]
    pub(in crate::app) fn is_armed_for_test(
        &self,
        slot: crate::ring_shortcut::MouseButtonSlot,
    ) -> bool {
        match slot {
            crate::ring_shortcut::MouseButtonSlot::Back => self.back.is_some(),
            crate::ring_shortcut::MouseButtonSlot::Forward => self.forward.is_some(),
            crate::ring_shortcut::MouseButtonSlot::Middle => false,
        }
    }

    fn release(
        &mut self,
        fs_idx: usize,
        source_epoch: u64,
        event: &crate::video::native_window::NativeVideoMouseButtonEvent,
    ) -> bool {
        let slot = match event.button {
            crate::video::native_window::NativeVideoMouseButton::Extra1 => {
                crate::ring_shortcut::MouseButtonSlot::Back
            }
            crate::video::native_window::NativeVideoMouseButton::Extra2 => {
                crate::ring_shortcut::MouseButtonSlot::Forward
            }
            _ => return false,
        };
        let matches = self.slot_mut(slot).is_some_and(|candidate| {
            candidate.as_ref().is_some_and(|hold| {
                hold.fs_idx == fs_idx
                    && hold.source_epoch == source_epoch
                    && hold.input_owner == event.owner
            })
        });
        if matches {
            let _ = self.take(slot);
        }
        matches
    }
}

/// Native XButton の物理 press を 1 action へ正規化する。
///
/// `CS_DBLCLKS` の 2 回目は `WM_XBUTTONDOWN` ではなく `WM_XBUTTONDBLCLK` として届くが、
/// decode 後はいずれも `down=true` なので同じ 1 press として扱う。release は action を
/// 持たず、native HWND が処理済みにした raw message だけがここへ届く。
#[cfg(windows)]
fn native_video_extra_button_press(
    event: crate::video::native_window::NativeVideoMouseButtonEvent,
) -> Option<bool> {
    use crate::video::native_window::NativeVideoMouseButton;

    if !event.down {
        return None;
    }
    match event.button {
        NativeVideoMouseButton::Extra1 => Some(false),
        NativeVideoMouseButton::Extra2 => Some(true),
        _ => None,
    }
}

#[cfg(all(test, windows))]
mod native_extra_button_press_tests {
    use super::*;
    use crate::video::native_window::{NativeVideoMouseButton, NativeVideoMouseButtonEvent};

    fn event(
        button: NativeVideoMouseButton,
        down: bool,
        double_click: bool,
    ) -> NativeVideoMouseButtonEvent {
        NativeVideoMouseButtonEvent {
            receipt: crate::mouse_seek_debug::test_receipt(1),
            owner: crate::video::native_window::test_mouse_input_owner(),
            button,
            down,
            double_click,
            x: 120,
            y: 80,
            shift: false,
            ctrl: false,
            #[cfg(feature = "test-script")]
            smoke_metadata: None,
        }
    }

    #[test]
    fn one_physical_xbutton_click_plans_one_action_and_double_click_plans_two() {
        let single = [
            event(NativeVideoMouseButton::Extra1, true, false),
            event(NativeVideoMouseButton::Extra1, false, false),
        ];
        let double = [
            event(NativeVideoMouseButton::Extra2, true, false),
            event(NativeVideoMouseButton::Extra2, false, false),
            event(NativeVideoMouseButton::Extra2, true, true),
            event(NativeVideoMouseButton::Extra2, false, false),
        ];

        assert_eq!(
            single
                .into_iter()
                .filter_map(native_video_extra_button_press)
                .collect::<Vec<_>>(),
            [false]
        );
        assert_eq!(
            double
                .into_iter()
                .filter_map(native_video_extra_button_press)
                .collect::<Vec<_>>(),
            [true, true]
        );
        assert_eq!(
            native_video_extra_button_press(event(NativeVideoMouseButton::Middle, true, false)),
            None
        );
    }
}

#[cfg(windows)]
pub(super) enum VideoSeekStripAxisState {
    Resolving { initial_time_secs: f64 },
    Ready(std::sync::Arc<crate::video::seek_strip::StripAxis>),
}

#[cfg(windows)]
pub(super) struct VideoSeekStripSession {
    session_id: crate::video::seek_strip::SeekStripSessionId,
    layout_revision: crate::video::seek_strip::SeekStripLayoutRevision,
    items_generation: u64,
    source_epoch: u64,
    presentation: VideoSeekStripPresentationState,
    owner_fs_idx: usize,
    video_path: std::path::PathBuf,
    audio_stream_index: Option<usize>,
    default_audio_stream_index: Option<usize>,
    duration_secs: f64,
    /// 帯が動画のどこを写しているか。
    ///
    /// **全体表示では `center` は状態ではなく導出値**で、`pin_whole_center` だけが書く。
    /// 帯が動かないので、中心は常に軸の真ん中 (場面) / 尺の真ん中 (波形) に置き、
    /// 動くのは赤線だけになる。
    span: crate::video::seek_strip_layout::SeekStripSpan,
    center: crate::video::seek_strip::SeekStripCenter,
    axis: VideoSeekStripAxisState,
    thumbnail_worker: Option<crate::video::seek_strip_thumbs::SeekStripThumbnailWorker>,
    wave_worker: Option<crate::video::seek_strip_wave::SeekStripWaveWorker>,
    completed_analysis: Option<crate::video::seek_strip_wave::CompletedTimelineAnalysis>,
    visible_count: usize,
    last_requested_center: Option<f64>,
    /// 直前にワーカーへ送った要求の id。**要求台帳ではない。**
    /// 「届いたか」は worker 側の cells で見る。ここは「まだ処理中か」を知るためだけに持つ。
    last_sent_thumbnail_request_id: Option<u64>,
    wave_raster_size: Option<(usize, usize)>,
    last_wave_request: Option<crate::video::seek_strip_wave::WaveRequestSignature>,
    pending_wave_span: Option<crate::video::seek_strip_wave::WaveSpan>,
    waveform_span_secs: f64,
    /// Preference rebuilds detach the old retained raster from request coverage, but keep this
    /// published image until the new worker atomically supplies its first paint.
    wave_holdover: Option<std::sync::Arc<crate::video::seek_strip_wave::WaveRaster>>,
    min_interval_secs: f64,
    drag_state: VideoSeekStripDragState,
    last_follow_recenter_at: Option<std::time::Instant>,
    /// 可視セルが Pending のまま埋まらない状態が続いた開始時刻。埋まったら消す。
    ///
    /// `maybe_emit_fill_wait` は**全部 ready になったときだけ**出るので、「埋まらなかった」側は
    /// 無言だった。実機で「末尾のセルが黒いまま」という報告が 2 度出たが、batch でも利用者の
    /// 手元でも再現しない。次に出たときに証拠が残るよう、ここで一度だけ理由を出す。
    visible_pending_since: Option<std::time::Instant>,
    visible_pending_reported: bool,
    /// ホイールでレンジ設定を変えた時点の [`crate::settings::save_generation`]。
    /// 変えていなければ `None`。
    ///
    /// ホイールは同じnative input batchのノッチ列を1 typed commandとして順に適用する。そのたびに
    /// `Settings::save` を呼ぶと
    /// 全設定の JSON 化 + SQLite transaction が UI スレッドで連続する。実測は既定設定で
    /// 1.3ms、VST3 プラグイン状態 1MB を持つ環境で 17ms (= 1 フレーム超)、さらに
    /// プロセス最初の保存には世代ローテ 7ms が付く。操作中はメモリ上の `settings` だけを
    /// 進め、セッションを閉じるときに 1 回だけ書く。
    ///
    /// 閉じる時点で世代が動いていれば、その save が全設定を書いた以上こちらの変更も
    /// 一緒に入っているので書かない。「保存済みか」を各 save 呼び出し側で個別に
    /// 記録し直さずに済ませるための持ち方。
    range_edited_at_save_generation: Option<u64>,
    #[cfg(feature = "test-script")]
    last_presented_receipt: Option<VideoSeekStripTestScriptReceipt>,
}

#[cfg(all(windows, feature = "test-script"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct VideoSeekStripTestScriptReceipt {
    visible: bool,
    source_epoch: u64,
    session_id: crate::video::seek_strip::SeekStripSessionId,
    generation: u64,
    layout_revision: Option<crate::video::seek_strip::SeekStripLayoutRevision>,
    reported_count: Option<usize>,
    window_applied: bool,
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VideoSeekStripPresentationState {
    AwaitingFirstPresent,
    Visible,
    Suspended,
}

#[cfg(all(test, windows))]
impl VideoSeekStripSession {
    /// 持ち越しの検証に要る 2 つ (動画と波形ワーカー) だけを持つセッション。
    /// 残りは「まだ何もしていない」に相当する値で埋める。
    pub(super) fn for_wave_holdover_test(
        video_path: std::path::PathBuf,
        worker: crate::video::seek_strip_wave::SeekStripWaveWorker,
    ) -> Self {
        Self {
            session_id: crate::video::seek_strip::SeekStripSessionId(1),
            layout_revision: crate::video::seek_strip::SeekStripLayoutRevision(1),
            items_generation: 0,
            source_epoch: 0,
            presentation: VideoSeekStripPresentationState::Visible,
            owner_fs_idx: 0,
            video_path,
            audio_stream_index: Some(0),
            default_audio_stream_index: Some(0),
            duration_secs: 600.0,
            span: crate::video::seek_strip_layout::SeekStripSpan::Window,
            center: crate::video::seek_strip::SeekStripCenter::Waveform {
                center_time_secs: 0.0,
            },
            axis: VideoSeekStripAxisState::Resolving {
                initial_time_secs: 0.0,
            },
            thumbnail_worker: None,
            wave_worker: Some(worker),
            completed_analysis: None,
            visible_count: 9,
            last_requested_center: None,
            last_sent_thumbnail_request_id: None,
            wave_raster_size: None,
            last_wave_request: None,
            pending_wave_span: None,
            waveform_span_secs: 30.0,
            wave_holdover: None,
            min_interval_secs: 1.0,
            drag_state: VideoSeekStripDragState::Idle,
            last_follow_recenter_at: None,
            visible_pending_since: None,
            visible_pending_reported: false,
            range_edited_at_save_generation: None,
            #[cfg(feature = "test-script")]
            last_presented_receipt: None,
        }
    }
}

#[cfg(all(test, windows))]
impl App {
    pub(in crate::app) fn seed_video_seek_strip_context_for_test(
        &mut self,
        video_path: std::path::PathBuf,
        worker: crate::video::seek_strip_wave::SeekStripWaveWorker,
        session_id: u64,
        visible_count: usize,
        next_session_id: u64,
    ) {
        let mut session = VideoSeekStripSession::for_wave_holdover_test(video_path, worker);
        session.session_id = crate::video::seek_strip::SeekStripSessionId(session_id);
        session.owner_fs_idx = self.fullscreen_idx.unwrap_or(0);
        session.items_generation = self.items_generation;
        session.visible_count = visible_count;
        self.video_seek_strip_runtime = VideoSeekStripRuntime::Open(Box::new(session));
        self.video_seek_strip_next_session_id = next_session_id;
    }

    pub(in crate::app) fn video_seek_strip_context_owner_for_test(
        &self,
    ) -> Option<(crate::video::seek_strip::SeekStripSessionId, usize, usize)> {
        self.video_seek_strip_runtime.context_owner_for_test()
    }
}

#[cfg(all(test, windows))]
impl VideoSeekStripRuntime {
    pub(super) fn context_owner_for_test(
        &self,
    ) -> Option<(crate::video::seek_strip::SeekStripSessionId, usize, usize)> {
        let VideoSeekStripRuntime::Open(session) = self else {
            return None;
        };
        Some((
            session.session_id,
            session.visible_count,
            session
                .wave_worker
                .as_ref()
                .map(|worker| worker.identity_for_test())
                .unwrap_or_default(),
        ))
    }
}

#[cfg(all(windows, feature = "test-script"))]
impl VideoSeekStripRuntime {
    pub(super) fn test_script_snapshot(&self) -> crate::test_script::TestScriptSeekStripSnapshot {
        let Self::Open(session) = self else {
            return crate::test_script::TestScriptSeekStripSnapshot::closed();
        };
        let worker = session
            .thumbnail_worker
            .as_ref()
            .map(|worker| worker.test_script_observation());
        let receipt = session.last_presented_receipt;
        crate::test_script::TestScriptSeekStripSnapshot {
            state: match session.presentation {
                VideoSeekStripPresentationState::AwaitingFirstPresent => "awaiting",
                VideoSeekStripPresentationState::Visible => "visible",
                VideoSeekStripPresentationState::Suspended => "suspended",
            }
            .to_string(),
            session_id: Some(session.session_id.0),
            source_epoch: Some(session.source_epoch),
            items_generation: Some(session.items_generation),
            owner_fs_idx: Some(session.owner_fs_idx),
            layout_revision: Some(session.layout_revision.0),
            mode: match session.center.mode() {
                crate::settings::VideoSeekStripMode::Thumbnails => "thumbnails",
                crate::settings::VideoSeekStripMode::Waveform => "waveform",
            }
            .to_string(),
            span: match session.span {
                crate::video::seek_strip_layout::SeekStripSpan::Window => "window",
                crate::video::seek_strip_layout::SeekStripSpan::Whole => "whole",
            }
            .to_string(),
            visible_count: Some(session.visible_count),
            axis_cell_count: match &session.axis {
                VideoSeekStripAxisState::Resolving { .. } => None,
                VideoSeekStripAxisState::Ready(axis) => Some(axis.cell_count()),
            },
            last_sent_request_id: session.last_sent_thumbnail_request_id,
            last_finished_request_id: worker
                .as_ref()
                .and_then(|worker| worker.last_finished_request_id),
            worker_instance_id: worker.as_ref().map(|worker| worker.instance_id),
            decoder_open_count: worker.as_ref().map(|worker| worker.decoder_open_count),
            worker_status: worker
                .as_ref()
                .map(|worker| worker.status)
                .unwrap_or("none")
                .to_string(),
            receipt_present: receipt.is_some(),
            receipt_visible: receipt.is_some_and(|receipt| receipt.visible),
            receipt_source_epoch: receipt.map(|receipt| receipt.source_epoch),
            receipt_session_id: receipt.map(|receipt| receipt.session_id.0),
            receipt_generation: receipt.map(|receipt| receipt.generation),
            receipt_layout_revision: receipt
                .and_then(|receipt| receipt.layout_revision.map(|v| v.0)),
            receipt_reported_count: receipt.and_then(|receipt| receipt.reported_count),
            receipt_window_applied: receipt.is_some_and(|receipt| receipt.window_applied),
        }
    }
}

#[cfg(windows)]
impl VideoSeekStripSession {
    fn render_stamp(&self) -> crate::video::seek_strip::SeekStripRenderStamp {
        crate::video::seek_strip::SeekStripRenderStamp {
            session_id: self.session_id,
            layout_revision: self.layout_revision,
        }
    }

    fn advance_layout_revision(&mut self) {
        self.layout_revision = crate::video::seek_strip::SeekStripLayoutRevision(
            self.layout_revision.0.saturating_add(1),
        );
        // Presentation activity is independent from layout. In particular, a canonical settings
        // edit while Suspended must not reopen polling/requests, and an edit while Visible does
        // not make already-presented pixels disappear. AwaitingFirstPresent is assigned only when
        // a resource session itself is created.
    }

    /// 全体表示の軸を、帯が報告したセル数へ合わせる。
    ///
    /// セル数は帯の幅と高さで決まるので、ウィンドウのリサイズや高さの変更で変わる。
    /// キーフレーム軸ではなく等間隔の格子を使うのは、**全体を等間隔で見渡すのが目的**
    /// だから。ワーカーは格子の時刻から許容幅内の近傍キーフレームを採るので、任意
    /// フレームの精密復号は起きない。
    fn rebuild_whole_axis_if_needed(&mut self) -> bool {
        if !matches!(
            self.center,
            crate::video::seek_strip::SeekStripCenter::Thumbnails { .. }
        ) {
            return false;
        }
        let cells = self.visible_count.max(1);
        let Some(axis) = crate::video::seek_strip::StripAxis::whole(self.duration_secs, cells)
        else {
            return false;
        };
        if let VideoSeekStripAxisState::Ready(current) = &self.axis
            && current.as_ref() == &axis
        {
            return false;
        }
        self.axis = VideoSeekStripAxisState::Ready(std::sync::Arc::new(axis));
        self.last_requested_center = None;
        self.last_sent_thumbnail_request_id = None;
        true
    }

    /// 全体表示の中心を導出値として置き直す。**ここだけが書く。**
    ///
    /// 帯は動かないので、中心は常に軸の真ん中 (場面) / 尺の真ん中 (波形) にある。
    /// 波形は「1 画面の範囲 = 尺」にすることで、周辺表示と同じ写像のまま全体を写す。
    fn pin_whole_center(&mut self) -> bool {
        match &mut self.center {
            crate::video::seek_strip::SeekStripCenter::Thumbnails { center_index } => {
                let VideoSeekStripAxisState::Ready(axis) = &self.axis else {
                    return false;
                };
                let pinned = axis.cell_count() as f64 * 0.5;
                if center_index.to_bits() == pinned.to_bits() {
                    return false;
                }
                *center_index = pinned;
            }
            crate::video::seek_strip::SeekStripCenter::Waveform { center_time_secs } => {
                if !self.duration_secs.is_finite() || self.duration_secs <= 0.0 {
                    return false;
                }
                let pinned = self.duration_secs * 0.5;
                if center_time_secs.to_bits() == pinned.to_bits()
                    && self.waveform_span_secs.to_bits() == self.duration_secs.to_bits()
                {
                    return false;
                }
                *center_time_secs = pinned;
                self.waveform_span_secs = self.duration_secs;
                self.last_wave_request = None;
                self.pending_wave_span = None;
            }
        }
        true
    }
}

#[cfg(windows)]
#[derive(Default)]
enum VideoSeekStripDragState {
    #[default]
    Idle,
    Dragging,
}

#[cfg(windows)]
#[derive(Default)]
pub(super) enum VideoSeekStripRuntime {
    #[default]
    Closed,
    Open(Box<VideoSeekStripSession>),
}

/// セッションをまたいで持ち越す波形ワーカーと、その持ち主の動画。
///
/// 持ち主を一緒に持つのは、**持ち越して良いかを最後に決めるのが動画の同一性**だから。
/// close cause は「同じ動画を見続けているか」しか答えられないので、拾う側で必ず照合する。
#[cfg(windows)]
pub(crate) struct HeldSeekStripWaveWorker {
    pub(super) owner_fs_idx: usize,
    pub(super) path: std::path::PathBuf,
    pub(super) audio_stream_index: Option<usize>,
    pub(super) source_epoch: u64,
    pub(super) items_generation: u64,
    pub(super) worker: crate::video::seek_strip_wave::SeekStripWaveWorker,
}

/// このセッション用の波形ワーカーを用意する。持ち越しが同じ動画のものなら、それを使う。
///
/// **新しく spawn したものと見分けが付かない状態で返す。** 呼び出し側は背景段の停止・再開を
/// 必ずしも触らないので、預けるときに止めた背景段はここで戻す。戻し忘れると、拾った側だけ
/// 全尺解析が進まないまま「速いはずの 2 回目」が永遠に埋まらない。
///
/// 別の動画のものは、この `take` で落ちて `Drop` が worker を止める。
#[cfg(windows)]
fn take_or_spawn_seek_strip_wave_worker(
    holdover: &mut Option<HeldSeekStripWaveWorker>,
    owner_fs_idx: usize,
    path: &std::path::Path,
    audio_stream_index: Option<usize>,
    default_audio_stream_index: Option<usize>,
    source_epoch: u64,
    items_generation: u64,
    cache: Option<std::sync::Arc<crate::video::tile_thumb_cache::TileThumbCache>>,
) -> crate::video::seek_strip_wave::SeekStripWaveWorker {
    if let Some(held) = holdover.take() {
        if held.owner_fs_idx == owner_fs_idx
            && held.audio_stream_index == audio_stream_index
            && held.source_epoch == source_epoch
            && held.items_generation == items_generation
            && crate::path_key::eq_keep_drive(&held.path, path)
        {
            held.worker.set_background_paused(false);
            crate::logger::log(format!(
                "[video-seek-strip] reused the held wave worker: {}",
                path.display()
            ));
            return held.worker;
        }
    }
    crate::video::seek_strip_wave::SeekStripWaveWorker::spawn(
        path.to_path_buf(),
        audio_stream_index,
        default_audio_stream_index,
        cache,
    )
}

#[cfg(windows)]
fn held_seek_strip_wave_worker_matches_current(
    held: &HeldSeekStripWaveWorker,
    current_fs_idx: usize,
    current_path: Option<&std::path::Path>,
    current_audio_stream_index: Option<usize>,
    current_source_epoch: Option<u64>,
    current_items_generation: u64,
) -> bool {
    held.owner_fs_idx == current_fs_idx
        && held.audio_stream_index == current_audio_stream_index
        && held.items_generation == current_items_generation
        && current_source_epoch == Some(held.source_epoch)
        && current_path.is_some_and(|path| crate::path_key::eq_keep_drive(&held.path, path))
}

/// 背景の全尺解析を走らせてよいのは、**波形を表示しているとき**だけ。
///
/// 表示しているモードが背景の仕事の持ち主、という規則をここ 1 か所に置く。
/// サムネイル側の worker は要求駆動なので、対になる述語は要らない (要求が止まれば寝る)。
#[cfg(windows)]
fn wave_background_paused_for_mode(mode: crate::settings::VideoSeekStripMode) -> bool {
    mode != crate::settings::VideoSeekStripMode::Waveform
}

/// 表示状態を変えるキー操作を、非表示を含む 5 値の次の状態へ写す。
///
/// 巡回だけが `cycle_set` を見る。内容を直接指名する操作は表示範囲を変えない
/// (場面と波形を行き来しても、周辺 / 全体の選択は保つ)。
#[cfg(windows)]
/// `last_span` は**利用者が最後に選んだ表示範囲**で、`Settings` が持つ。
///
/// 非表示から戻す操作でこれを `current.span()` から取らないこと。`SeekStripView::span()` は
/// 非表示のとき「寸法を解決するための既定値」として周辺表示を返す綴りで、利用者の選択では
/// ない。同じ 1 つの述語を 2 つの問いに使うと、メニューで「波形 (全体)」を選んで閉じ、同じ
/// キーで開き直しただけで「波形 (周辺)」に変わる (v3.5.0 レビュー F07)。
fn requested_video_seek_strip_view(
    action: KeyAction,
    current: crate::video::seek_strip_layout::SeekStripView,
    last_choice: crate::settings::VideoSeekStripMode,
    last_span: crate::video::seek_strip_layout::SeekStripSpan,
    cycle_set: crate::video::seek_strip_layout::SeekStripCycleSet,
    strip_available: bool,
) -> Option<crate::video::seek_strip_layout::SeekStripView> {
    use crate::video::seek_strip_layout::SeekStripView;
    if !strip_available {
        return None;
    }
    let span = if current.is_visible() {
        current.span()
    } else {
        last_span
    };
    match action {
        KeyAction::VideoSeekStripCycle => Some(cycle_set.next(current)),
        KeyAction::VideoSeekStripToggle => Some(if current.is_visible() {
            SeekStripView::Hidden
        } else {
            SeekStripView::showing(last_choice, span)
        }),
        KeyAction::VideoSeekStripNone => Some(SeekStripView::Hidden),
        KeyAction::VideoSeekStripThumbnails => Some(SeekStripView::showing(
            crate::settings::VideoSeekStripMode::Thumbnails,
            span,
        )),
        KeyAction::VideoSeekStripWaveform => Some(SeekStripView::showing(
            crate::settings::VideoSeekStripMode::Waveform,
            span,
        )),
        _ => None,
    }
}

#[cfg(windows)]
pub(super) fn send_normalize_message_with_wake(
    tx: &mpsc::Sender<crate::app::normalize::NormalizeMessage>,
    ui_wake: &crate::video::VideoUiWake,
    message: crate::app::normalize::NormalizeMessage,
) -> bool {
    if tx.send(message).is_ok() {
        ui_wake.wake();
        true
    } else {
        false
    }
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VideoAudioEnterSource {
    EguiKey,
    NativeKey,
    NativeOutputEvent,
    DeferredCompletion,
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VideoAdjustSlotInputSource {
    EguiKey,
    NativeKey,
}

#[cfg(windows)]
pub(super) fn toggle_native_video_bar_lock_setting(
    settings: &mut crate::settings::Settings,
    bar: crate::video::NativeVideoBar,
) -> bool {
    match bar {
        crate::video::NativeVideoBar::Top => {
            settings.video_top_bar_locked = !settings.video_top_bar_locked;
            settings.video_top_bar_locked
        }
        crate::video::NativeVideoBar::Seek => {
            let current = settings.video_bottom_lock();
            let updated = current.with_bar(!current.bar_locked());
            settings.set_video_bottom_lock(updated);
            updated.bar_locked()
        }
    }
}

#[cfg(windows)]
pub(super) fn toggle_native_video_seek_strip_lock_setting(
    settings: &mut crate::settings::Settings,
) -> bool {
    let locked = !settings.video_bottom_lock().strip_locked();
    settings.set_video_seek_strip_locked(locked);
    settings.video_bottom_lock().strip_locked()
}

#[cfg(windows)]
impl VideoAdjustSlotInputSource {
    const fn as_str(self) -> &'static str {
        match self {
            Self::EguiKey => "egui_key",
            Self::NativeKey => "native_key",
        }
    }
}

#[cfg(windows)]
impl VideoAudioEnterSource {
    const fn as_str(self) -> &'static str {
        match self {
            Self::EguiKey => "egui_key",
            Self::NativeKey => "native_key",
            Self::NativeOutputEvent => "native_output_event",
            Self::DeferredCompletion => "deferred_completion",
        }
    }
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VideoAudioEnterRejectReason {
    AlreadyActive,
    ItemOrFullscreenMismatch,
    TransitionInProgress {
        mode_switch: bool,
        source_swap: bool,
        detached_host_switch: bool,
    },
    PresenterUnavailable,
    NoAudioTrack,
    DetachedEntryTargetUnavailable,
}

#[cfg(windows)]
impl VideoAudioEnterRejectReason {
    fn format(self) -> String {
        match self {
            Self::AlreadyActive => "already_active".to_string(),
            Self::ItemOrFullscreenMismatch => "item_or_fullscreen_mismatch".to_string(),
            Self::TransitionInProgress {
                mode_switch,
                source_swap,
                detached_host_switch,
            } => format!(
                "transition_in_progress(mode_switch={mode_switch},source_swap={source_swap},detached_host_switch={detached_host_switch})"
            ),
            Self::PresenterUnavailable => "presenter_unavailable".to_string(),
            Self::NoAudioTrack => "no_audio_track".to_string(),
            Self::DetachedEntryTargetUnavailable => "detached_entry_target_unavailable".to_string(),
        }
    }
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VideoAudioEnterGate {
    AlreadyActive(bool),
    ItemOrFullscreen {
        is_video: bool,
        fullscreen_matches: bool,
    },
    Transition {
        mode_switch: bool,
        source_swap: bool,
        detached_host_switch: bool,
    },
    PresenterAvailable(bool),
    AudioTrackMissing(bool),
    DetachedEntryTarget {
        detached: bool,
        target_available: bool,
    },
}

#[cfg(windows)]
fn video_audio_enter_gate_rejection(
    gate: VideoAudioEnterGate,
) -> Option<VideoAudioEnterRejectReason> {
    match gate {
        VideoAudioEnterGate::AlreadyActive(active) => {
            active.then_some(VideoAudioEnterRejectReason::AlreadyActive)
        }
        VideoAudioEnterGate::ItemOrFullscreen {
            is_video,
            fullscreen_matches,
        } => (!is_video || !fullscreen_matches)
            .then_some(VideoAudioEnterRejectReason::ItemOrFullscreenMismatch),
        VideoAudioEnterGate::Transition {
            mode_switch,
            source_swap,
            detached_host_switch,
        } => (mode_switch || source_swap || detached_host_switch).then_some(
            VideoAudioEnterRejectReason::TransitionInProgress {
                mode_switch,
                source_swap,
                detached_host_switch,
            },
        ),
        VideoAudioEnterGate::PresenterAvailable(available) => {
            (!available).then_some(VideoAudioEnterRejectReason::PresenterUnavailable)
        }
        VideoAudioEnterGate::AudioTrackMissing(missing) => {
            missing.then_some(VideoAudioEnterRejectReason::NoAudioTrack)
        }
        VideoAudioEnterGate::DetachedEntryTarget {
            detached,
            target_available,
        } => (detached && !target_available)
            .then_some(VideoAudioEnterRejectReason::DetachedEntryTargetUnavailable),
    }
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VideoAudioEnterOutcome {
    Rejected(VideoAudioEnterRejectReason),
    Entered,
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VideoAudioToggleOutcome {
    ExitedVst,
    RequestedVideoModeExit,
    RequestedAudioModeEnter(VideoAudioEnterOutcome),
}

#[cfg(windows)]
fn format_video_audio_enter_result(
    source: VideoAudioEnterSource,
    fs_idx: usize,
    outcome: VideoAudioEnterOutcome,
) -> String {
    let outcome = match outcome {
        VideoAudioEnterOutcome::Rejected(reason) => format!("rejected:{}", reason.format()),
        VideoAudioEnterOutcome::Entered => "entered".to_string(),
    };
    format!(
        "[video-audio] enter result source={} fs_idx={} outcome={}",
        source.as_str(),
        fs_idx,
        outcome
    )
}

#[cfg(windows)]
fn log_video_audio_enter_request(source: VideoAudioEnterSource, fs_idx: usize) {
    crate::logger::log(format!(
        "[video-audio] enter request source={} fs_idx={fs_idx}",
        source.as_str()
    ));
}

#[cfg(windows)]
fn log_video_audio_enter_result(
    source: VideoAudioEnterSource,
    fs_idx: usize,
    outcome: VideoAudioEnterOutcome,
) {
    crate::logger::log(format_video_audio_enter_result(source, fs_idx, outcome));
}

#[cfg(all(test, windows))]
thread_local! {
    static VIDEO_AUDIO_ENTER_REQUESTS_FOR_TEST:
        std::cell::RefCell<Vec<(usize, VideoAudioEnterSource)>> = const {
            std::cell::RefCell::new(Vec::new())
        };
}

#[cfg(all(test, windows))]
pub(crate) fn clear_video_audio_enter_requests_for_test() {
    VIDEO_AUDIO_ENTER_REQUESTS_FOR_TEST.with(|requests| requests.borrow_mut().clear());
}

#[cfg(all(test, windows))]
pub(crate) fn take_video_audio_enter_requests_for_test() -> Vec<(usize, VideoAudioEnterSource)> {
    VIDEO_AUDIO_ENTER_REQUESTS_FOR_TEST.with(|requests| std::mem::take(&mut *requests.borrow_mut()))
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NativeVideoKeyBlockReason {
    MusicVstShell,
    NormalizeModal,
}

#[cfg(windows)]
impl NativeVideoKeyBlockReason {
    const fn as_str(self) -> &'static str {
        match self {
            Self::MusicVstShell => "music_vst_shell",
            Self::NormalizeModal => "normalize_modal",
        }
    }
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NativeVideoBookPreferredAppliedTo {
    Book,
    Item,
    Unavailable,
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NativeVideoFixedKeyAction {
    ExitMusicVstShell,
    ExitVideoAudioVst,
    CloseDetachedSession,
    CancelNormalizeScan,
    CloseVideoSeekStrip,
    CloseVideoTileMode,
    CloseFullscreen,
    TileCursorPrevious,
    TileCursorNext,
    SeekBackMedium,
    SeekForwardMedium,
    MouseBack,
    MouseForward,
    RatingItem(u8),
    RatingContainer(u8),
    RatingItemStep(crate::keymap::RatingStepDirection),
    RatingContainerStep(crate::keymap::RatingStepDirection),
    RatingBookPreferred {
        applied_to: NativeVideoBookPreferredAppliedTo,
        edit: crate::keymap::RatingEdit,
    },
    ComparisonUnsupported,
}

#[cfg(windows)]
impl NativeVideoFixedKeyAction {
    fn format(self) -> String {
        match self {
            Self::ExitMusicVstShell => "exit_music_vst_shell".to_string(),
            Self::ExitVideoAudioVst => "exit_video_audio_vst".to_string(),
            Self::CloseDetachedSession => "close_detached_session".to_string(),
            Self::CancelNormalizeScan => "cancel_normalize_scan".to_string(),
            Self::CloseVideoSeekStrip => "close_video_seek_strip".to_string(),
            Self::CloseVideoTileMode => "close_video_tile_mode".to_string(),
            Self::CloseFullscreen => "close_fullscreen".to_string(),
            Self::TileCursorPrevious => "tile_cursor_previous".to_string(),
            Self::TileCursorNext => "tile_cursor_next".to_string(),
            Self::SeekBackMedium => "seek_back_medium".to_string(),
            Self::SeekForwardMedium => "seek_forward_medium".to_string(),
            Self::MouseBack => "mouse_back".to_string(),
            Self::MouseForward => "mouse_forward".to_string(),
            Self::RatingItem(stars) => format!("rating_item_{stars}"),
            Self::RatingContainer(stars) => format!("rating_container_{stars}"),
            Self::RatingItemStep(direction) => format!("rating_item_step_{direction:?}"),
            Self::RatingContainerStep(direction) => format!("rating_container_step_{direction:?}"),
            Self::RatingBookPreferred { applied_to, edit } => {
                let target = match applied_to {
                    NativeVideoBookPreferredAppliedTo::Book => "book",
                    NativeVideoBookPreferredAppliedTo::Item => "item",
                    NativeVideoBookPreferredAppliedTo::Unavailable => "unavailable",
                };
                format!("rating_book_preferred_{target}_{edit:?}")
            }
            Self::ComparisonUnsupported => "comparison_unsupported".to_string(),
        }
    }
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NativeVideoKeyOutcome {
    Blocked(NativeVideoKeyBlockReason),
    Action(KeyAction),
    FixedAction(NativeVideoFixedKeyAction),
    NoMatch,
}

#[cfg(windows)]
impl NativeVideoKeyOutcome {
    fn format(self) -> String {
        match self {
            Self::Blocked(reason) => format!("blocked:{}", reason.as_str()),
            Self::Action(action) => format!("action:{}", action.ini_name()),
            Self::FixedAction(action) => format!("action:{}", action.format()),
            Self::NoMatch => "no_match".to_string(),
        }
    }
}

#[cfg(windows)]
#[derive(Clone, Debug)]
struct NativeVideoKeyDiagnosticRecord {
    seq: u64,
    fs_idx: usize,
    presentation: ViewerPresentation,
    video_audio_mode: Option<usize>,
    music_vst_shell: bool,
    foreground_hwnd: u64,
    presenter_hwnd: u64,
    key: crate::video::native_window::NativeVideoKeyEvent,
    outcome: NativeVideoKeyOutcome,
}

#[cfg(windows)]
fn viewer_presentation_diagnostic_name(presentation: ViewerPresentation) -> &'static str {
    match presentation {
        ViewerPresentation::MainWindow => "in_window",
        ViewerPresentation::Fullscreen => "fullscreen",
        ViewerPresentation::DetachedWindow => "detached",
    }
}

#[cfg(windows)]
fn format_native_video_key_diagnostic_fields(record: &NativeVideoKeyDiagnosticRecord) -> String {
    format!(
        "seq={} virtual_key=0x{:02X} scan_code=0x{:04X} extended={} ctrl={} shift={} alt={} \
         repeat={} fs_idx={} presentation={} video_audio_mode={:?} music_vst_shell={} \
         foreground_hwnd=0x{:X} presenter_hwnd=0x{:X} outcome={}",
        record.seq,
        record.key.virtual_key,
        record.key.scan_code,
        record.key.extended,
        record.key.ctrl,
        record.key.shift,
        record.key.alt,
        record.key.repeat,
        record.fs_idx,
        viewer_presentation_diagnostic_name(record.presentation),
        record.video_audio_mode,
        record.music_vst_shell,
        record.foreground_hwnd,
        record.presenter_hwnd,
        record.outcome.format(),
    )
}

#[cfg(windows)]
fn format_native_video_key_diagnostic(record: &NativeVideoKeyDiagnosticRecord) -> String {
    format!(
        "[native-video-key] {}",
        format_native_video_key_diagnostic_fields(record)
    )
}

#[cfg(windows)]
#[derive(Clone, Debug)]
struct NativeVideoKeyRepeatBatch {
    first: NativeVideoKeyDiagnosticRecord,
    last: NativeVideoKeyDiagnosticRecord,
    count: u64,
    outcomes: Vec<(NativeVideoKeyOutcome, u64)>,
}

#[cfg(windows)]
impl NativeVideoKeyRepeatBatch {
    fn new(record: NativeVideoKeyDiagnosticRecord) -> Self {
        Self {
            first: record.clone(),
            last: record.clone(),
            count: 1,
            outcomes: vec![(record.outcome, 1)],
        }
    }

    fn observe(&mut self, record: NativeVideoKeyDiagnosticRecord) {
        self.last = record.clone();
        self.count = self.count.saturating_add(1);
        if let Some((_, count)) = self
            .outcomes
            .iter_mut()
            .find(|(outcome, _)| *outcome == record.outcome)
        {
            *count = count.saturating_add(1);
        } else {
            self.outcomes.push((record.outcome, 1));
        }
    }
}

#[cfg(windows)]
fn format_native_video_key_repeat_batch(batch: &NativeVideoKeyRepeatBatch) -> String {
    let outcomes = batch
        .outcomes
        .iter()
        .map(|(outcome, count)| format!("{}={count}", outcome.format()))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "[native-video-key] repeat_batch count={} seq_first={} seq_last={} outcomes=[{}] \
         first=({}) last=({})",
        batch.count,
        batch.first.seq,
        batch.last.seq,
        outcomes,
        format_native_video_key_diagnostic_fields(&batch.first),
        format_native_video_key_diagnostic_fields(&batch.last),
    )
}

#[cfg(windows)]
#[derive(Debug, Default)]
struct NativeVideoKeyRepeatRateState {
    generation: u64,
    batch: Option<NativeVideoKeyRepeatBatch>,
}

#[cfg(windows)]
static NATIVE_VIDEO_KEY_SEQUENCE: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

#[cfg(windows)]
static NATIVE_VIDEO_KEY_REPEAT_RATE_STATE: std::sync::OnceLock<
    std::sync::Mutex<NativeVideoKeyRepeatRateState>,
> = std::sync::OnceLock::new();

#[cfg(windows)]
const NATIVE_VIDEO_KEY_REPEAT_LOG_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);

#[cfg(windows)]
fn log_native_video_key_diagnostic(record: NativeVideoKeyDiagnosticRecord) {
    if !record.key.repeat {
        crate::logger::log(format_native_video_key_diagnostic(&record));
        return;
    }

    let rate_state = NATIVE_VIDEO_KEY_REPEAT_RATE_STATE.get_or_init(Default::default);
    let generation = match rate_state.lock() {
        Ok(mut state) => {
            if let Some(batch) = state.batch.as_mut() {
                batch.observe(record);
                return;
            }
            state.generation = state.generation.wrapping_add(1);
            let generation = state.generation;
            state.batch = Some(NativeVideoKeyRepeatBatch::new(record));
            generation
        }
        Err(_) => {
            crate::logger::log(format_native_video_key_diagnostic(&record));
            return;
        }
    };

    let spawn_result = std::thread::Builder::new()
        .name("native-video-key-repeat-log".to_string())
        .spawn(move || {
            std::thread::sleep(NATIVE_VIDEO_KEY_REPEAT_LOG_INTERVAL);
            let batch = NATIVE_VIDEO_KEY_REPEAT_RATE_STATE
                .get_or_init(Default::default)
                .lock()
                .ok()
                .and_then(|mut state| {
                    (state.generation == generation)
                        .then(|| state.batch.take())
                        .flatten()
                });
            if let Some(batch) = batch {
                crate::logger::log(format_native_video_key_repeat_batch(&batch));
            }
        });
    if spawn_result.is_err() {
        let batch = rate_state.lock().ok().and_then(|mut state| {
            (state.generation == generation)
                .then(|| state.batch.take())
                .flatten()
        });
        if let Some(batch) = batch {
            crate::logger::log(format_native_video_key_repeat_batch(&batch));
        }
    }
}

#[cfg(windows)]
fn main_iconic_video_source_enabled(
    detached_or_switching: bool,
    is_video: bool,
    music_view_active: bool,
) -> bool {
    !detached_or_switching && is_video && !music_view_active
}

/// 動画ピン留めの「ピン位置のフレームをサムネ DB に書き戻す」非同期待ち用。
///
/// ピン留めボタンが押されたが thumb worker キャッシュにそのフレームがまだ無い場合、
/// 1 件だけ pending を保持して `tick_pending_pin_thumb_refresh` が後続フレームで
/// 完了をポーリングし、揃ったところで `VideoPinDb::set_pin` を再呼び出ししてグリッド
/// サムネに反映する (`video_thumb_overrides_dirty_paths` を立て直す)。
#[cfg(windows)]
pub(crate) struct PendingPinThumbRefresh {
    pub(crate) fs_idx: usize,
    pub(crate) path: std::path::PathBuf,
    pub(crate) pts: f64,
    pub(crate) started_at: std::time::Instant,
}

#[cfg(windows)]
enum MarkerThumbSave {
    Pin {
        pts_secs: f64,
        thumb_webp: Vec<u8>,
        cached: VideoMarkerCachedThumbnail,
    },
    Bookmark {
        id: i64,
        thumb_webp: Vec<u8>,
        cached: VideoMarkerCachedThumbnail,
    },
    Chapter {
        pts_secs: f64,
        thumb_webp: Vec<u8>,
        cached: VideoMarkerCachedThumbnail,
    },
}

#[cfg(windows)]
#[derive(Clone, Copy)]
enum MarkerThumbSaveTarget {
    Pin,
    Bookmark { id: i64 },
    Chapter,
}

#[cfg(windows)]
fn encode_native_overlay_thumbnail_webp(
    thumbnail: &crate::video::native_presenter::NativeOverlayThumbnail,
) -> Option<Vec<u8>> {
    let expected_len = thumbnail.width as usize * thumbnail.height as usize * 4;
    if thumbnail.width == 0 || thumbnail.height == 0 || thumbnail.rgba.len() != expected_len {
        return None;
    }
    let encoder = webp::Encoder::from_rgba(&thumbnail.rgba, thumbnail.width, thumbnail.height);
    let webp = encoder.encode(75.0).to_vec();
    (!webp.is_empty()).then_some(webp)
}

#[cfg(windows)]
fn encode_native_overlay_tile_thumbnail_webp(
    thumbnail: &crate::video::native_presenter::NativeOverlayTileThumbnail,
) -> Option<Vec<u8>> {
    let expected_len = thumbnail.width as usize * thumbnail.height as usize * 4;
    if thumbnail.width == 0 || thumbnail.height == 0 || thumbnail.rgba.len() != expected_len {
        return None;
    }
    let encoder =
        webp::Encoder::from_rgba(thumbnail.rgba.as_slice(), thumbnail.width, thumbnail.height);
    let webp = encoder.encode(75.0).to_vec();
    (!webp.is_empty()).then_some(webp)
}

#[cfg(windows)]
struct NativeVideoSourceSwapStarted {
    from_idx: usize,
    target_idx: usize,
    target_path: std::path::PathBuf,
    source_epoch: u64,
    started_at: std::time::Instant,
}

#[cfg(windows)]
pub(crate) struct NativeVideoOpenPending {
    pub(crate) idx: usize,
    pub(crate) path: std::path::PathBuf,
    pub(crate) from_grid: FsGridOpenIntent,
    pub(crate) playback_origin: crate::video::PlaybackStartOrigin,
    pub(crate) autoplay_override: Option<bool>,
    pub(crate) ignore_resume: bool,
    pub(crate) wait_for_detached_host: bool,
    pub(crate) requested_at: std::time::Instant,
    pub(crate) deadline: std::time::Instant,
    pub(crate) input_seq: u64,
    /// Owner identity at enqueue time. Residence and window binding may change while the host is
    /// being created, but the context identity does not.
    pub(crate) owner_context_id: ViewerContextId,
    /// poll が直前に見送った理由。**毎フレーム同じ理由を出さないためだけの記憶**で、
    /// 判断には使わない。見送りが無言だと「開かないまま静かに止まった」が観測できない。
    pub(crate) last_declined: Option<&'static str>,
}

#[cfg(windows)]
const NATIVE_VIDEO_NAV_SWAP_DEBOUNCE_MS: u64 = 120;

#[cfg(windows)]
pub(crate) struct NativeVideoSourceSwapPending {
    pub(crate) from_idx: usize,
    /// Immutable path of the source still displayed while the target is preparing.
    pub(crate) from_path: std::path::PathBuf,
    pub(crate) target_idx: usize,
    pub(crate) target_path: std::path::PathBuf,
    pub(crate) native_output: crate::video::NativeVideoOutput,
    pub(crate) autoplay_override: Option<bool>,
    pub(crate) ignore_resume: bool,
    pub(crate) show_preparing_overlay: bool,
    pub(crate) reason: &'static str,
    pub(crate) requested_at: std::time::Instant,
    pub(crate) deadline: std::time::Instant,
    pub(crate) input_seq: u64,
    pub(crate) history_trigger: crate::app::HistoryTrigger,
    pub(crate) cursor_state: crate::ui_fullscreen::FullscreenCursorState,
    /// ParkedLive poll 中に enqueue された source-swap なら、その owner window id。
    /// Completion が別フレームへずれても通常 `open_fullscreen` 経路へ漏らさないため、
    /// enqueue 時点の事実として焼き込む。
    pub(crate) parked_live_window_id: Option<u64>,
    /// Inc 7: この swap 完了後に「動画→音声モード」を再確立する (音声モードの動画が連続
    /// 再生 EOF で次動画へ送られたケース)。true なら completion の `open_fullscreen` 後に
    /// `enter_video_audio_mode` を呼び、hidden presenter を維持したまま音楽ビューへ戻す。
    pub(crate) audio_mode_after_swap: bool,
}

#[cfg(windows)]
#[derive(Clone)]
pub(crate) struct VideoResumePreviewCacheEntry {
    pub(crate) path_key: String,
    pub(crate) timestamp_ms: i64,
    pub(crate) video_mtime: i64,
    pub(crate) min_tile_w: u32,
    pub(crate) thumbnail: crate::video::native_presenter::NativeOverlayTileThumbnail,
}

#[cfg(windows)]
const VIDEO_RESUME_PREVIEW_SESSION_CACHE_CAP: usize = 8;

/// Norm 操作 (toggle ON / OFF / scan 完了) を 1 セットで適用するヘルパー。
///
/// 3 箇所 (`disable_normalize_globally` / `apply_normalize_gain_db_to_player` /
/// scan 完了パス) を集約することで perf event の漏れを防ぐ。
///
/// ## 実装方針 (= 2026-05-11 修正、Codex 助言)
///
/// **`clear_audio_output_buffer()` を呼ばない**。`set_normalize_gain` だけを呼ぶ。
/// 理由:
/// - 汎用 `clear_audio_output_buffer` は `raw_pending` (= 通常 5 秒分の先読み) を
///   捨てる。Norm では decoder flush しないので、捨てた直後に届く新しい audio frame
///   の audible PTS が master clock から 5 秒先行し、wall-rate cap で追従できず、
///   **A/V offset = −5000ms 級の永続ズレ**が残った (= 過去ログで実測、各 toggle 毎に
///   累積し最終的に −20s に達した)。
/// - clear せずに `set_normalize_gain` だけ呼ぶと、既存 `processed` の最大 ~100ms 分は
///   旧 gain のまま再生されるが、`raw_pending` 経由で新 gain が次の chunk から自然に
///   反映される。100ms 程度の音量ズレは知覚しにくく、A/V offset は飛ばない。
///
/// ## 計装内容
/// - `video.norm_apply_begin`: 直前の master clock pos / 最後に表示した video PTS
/// - `video.norm_apply_end`: 適用後の master clock pos
///
/// 修正前後の比較は `analyze_perf.py av_drift` で `A/V offset` を見ればよい
/// (= 修正前は累積 −20s 級、修正後は ±数十 ms に収まるはず)。
#[cfg(windows)]
pub(super) fn apply_normalize_gain_with_perf(
    player: &crate::video::VideoPlayer,
    fs_idx: usize,
    stream_index: usize,
    new_gain_linear: f64,
    new_gain_db: f32,
    reason: &'static str,
) {
    if crate::perf::is_enabled() {
        crate::perf::event(
            "video",
            "norm_apply_begin",
            None,
            0,
            &[
                ("fs_idx", serde_json::Value::from(fs_idx as i64)),
                (
                    "stream_id",
                    player
                        .audio_stream_id()
                        .map_or(serde_json::Value::Null, serde_json::Value::from),
                ),
                (
                    "source_epoch",
                    player
                        .native_source_epoch()
                        .map_or(serde_json::Value::Null, serde_json::Value::from),
                ),
                ("gain_db", serde_json::Value::from(new_gain_db as f64)),
                ("reason", serde_json::Value::from(reason)),
                ("now", serde_json::Value::from(player.position())),
                (
                    "video_pts",
                    serde_json::Value::from(player.last_displayed_pts_secs().unwrap_or(f64::NAN)),
                ),
            ],
        );
    }
    // ⚠️ clear_audio_output_buffer() は呼ばない (上記 doc コメント参照)。
    // set_normalize_gain は atomic store だけで buffer は触らないので、
    // 既存 processed (~100ms) は旧 gain で鳴り続け、その後 raw_pending 経由で
    // 新 gain に切り替わる。A/V offset は連続性を保つ。
    player.set_normalize_gain_for_stream(stream_index, new_gain_linear);
    if crate::perf::is_enabled() {
        crate::perf::event(
            "video",
            "norm_apply_end",
            None,
            0,
            &[
                ("fs_idx", serde_json::Value::from(fs_idx as i64)),
                (
                    "stream_id",
                    player
                        .audio_stream_id()
                        .map_or(serde_json::Value::Null, serde_json::Value::from),
                ),
                (
                    "source_epoch",
                    player
                        .native_source_epoch()
                        .map_or(serde_json::Value::Null, serde_json::Value::from),
                ),
                ("now", serde_json::Value::from(player.position())),
            ],
        );
    }
}

impl App {
    pub(crate) fn normalize_key_for_player(
        &self,
        fs_idx: usize,
    ) -> Option<crate::app::normalize::NormalizeTargetKey> {
        let FsCacheEntry::Video { player, .. } = self.fs_cache.get(&fs_idx)? else {
            return None;
        };
        Some(crate::app::normalize::NormalizeTargetKey::new(
            fs_idx,
            player.path().clone(),
            player.applied_audio_stream_index()?,
        ))
    }

    pub(crate) fn normalize_ui_state_for_player(
        &self,
        fs_idx: usize,
    ) -> crate::video::normalize_types::NormalizeUiState {
        self.normalize_key_for_player(fs_idx)
            .and_then(|key| self.normalize_ui_states.get(&key).copied())
            .unwrap_or(crate::video::normalize_types::NormalizeUiState::Off)
    }

    pub(super) fn set_normalize_ui_state_for_player(
        &mut self,
        fs_idx: usize,
        state: crate::video::normalize_types::NormalizeUiState,
    ) {
        if let Some(key) = self.normalize_key_for_player(fs_idx) {
            self.normalize_ui_states.insert(key, state);
        }
    }

    pub(super) fn start_normalize_lookup_for_stream(&mut self, fs_idx: usize, stream_index: usize) {
        if !self.settings.audio_normalize_enabled {
            return;
        }
        let target = self.settings.clamped_audio_normalize_target_lufs_milli();
        let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) else {
            return;
        };
        let Some(info) = player.info() else { return };
        let Some(request) = player.begin_normalize_lookup(stream_index, target) else {
            return;
        };
        let key = crate::app::normalize::NormalizeTargetKey::new(
            fs_idx,
            player.path().clone(),
            stream_index,
        );
        let owner_context_id = self.projected_viewer_context_id();
        self.normalize_ui_states.insert(
            key.clone(),
            crate::video::normalize_types::NormalizeUiState::OnUnmeasured,
        );
        let default_stream_index = info.default_audio_stream_index;
        let tx = self.normalize_lookup_tx.clone();
        let wake = player.ui_wake_handle();
        let db_path = crate::audio_normalize_db::AudioNormalizeDb::db_path();
        let worker_key = key.clone();
        let spawned = std::thread::Builder::new()
            .name("normalize-lookup".to_owned())
            .spawn(move || {
                let result =
                    crate::audio_normalize_db::AudioNormalizeDb::open_read_only_at(&db_path)
                        .map_err(|error| error.to_string())
                        .and_then(|db| {
                            db.lookup_checked(
                                &worker_key.file_path,
                                target,
                                stream_index,
                                default_stream_index,
                            )
                        });
                let _ = tx.send(crate::app::normalize::NormalizeLookupMessage {
                    owner_context_id,
                    key: worker_key,
                    request,
                    result,
                });
                wake.wake();
            });
        if let Err(error) = spawned {
            crate::logger::log(format!("normalize lookup worker spawn failed: {error}"));
            if player.resolve_normalize_lookup(request, 1.0) {
                self.normalize_ui_states.insert(
                    key,
                    crate::video::normalize_types::NormalizeUiState::OnUnmeasured,
                );
            }
        }
    }

    /// Resolve only tracks that can currently supply audio. A switch keeps the
    /// applied track audible until demux commits the desired one, so both may
    /// need a lookup after a global Norm reset.
    pub(super) fn start_normalize_lookups_for_selected_tracks(&mut self, fs_idx: usize) {
        use crate::video::normalize_gain::NormalizeTrackGain;
        let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) else {
            return;
        };
        let applied = player.applied_audio_stream_index();
        let desired = player
            .audio_track_selection()
            .and_then(|selection| selection.switch_candidate())
            .map(|choice| choice.stream_index);
        let unresolved =
            [applied, desired.filter(|stream| Some(*stream) != applied)].map(|track| {
                track.filter(|stream| {
                    matches!(
                        player.normalize_track_gain(*stream),
                        NormalizeTrackGain::Pending(None)
                    )
                })
            });
        for stream in unresolved.into_iter().flatten() {
            self.start_normalize_lookup_for_stream(fs_idx, stream);
        }
    }

    pub(super) fn poll_normalize_lookups(&mut self) {
        use crate::app::viewer_context_registry::ContextResidence;
        use crate::video::normalize_types::NormalizeUiState;
        while let Ok(message) = self.normalize_lookup_rx.try_recv() {
            if matches!(
                self.viewer_context_residence(message.owner_context_id),
                ContextResidence::Mounted | ContextResidence::AtRest | ContextResidence::Building
            ) {
                self.normalize_lookup_pending
                    .entry(message.owner_context_id)
                    .or_default()
                    .push(message);
            }
        }
        // A worker may finish after its viewer was retired; never retain its result.
        let live_ids = self.viewer_context_ids();
        self.normalize_lookup_pending
            .retain(|owner, _| live_ids.contains(owner));
        let owner = self.projected_viewer_context_id();
        for message in self
            .normalize_lookup_pending
            .remove(&owner)
            .unwrap_or_default()
        {
            let mut key = message.key;
            // Snapshot reorder can change fs_idx while the worker is running.
            // The request epoch identifies the player table; locate it within
            // the owning viewer before updating per-index UI state.
            let Some(fs_idx) = self.fs_cache.iter().find_map(|(&idx, entry)| {
                let FsCacheEntry::Video { player, .. } = entry else {
                    return None;
                };
                (player.path() == key.file_path.as_path()
                    && matches!(player.normalize_track_gain(key.stream_index),
                        crate::video::normalize_gain::NormalizeTrackGain::Pending(Some(request))
                            if request == message.request))
                .then_some(idx)
            }) else {
                continue;
            };
            key.fs_idx = fs_idx;
            let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) else {
                unreachable!("lookup owner disappeared during one UI poll")
            };
            #[cfg(windows)]
            let applied = player.applied_audio_stream_index() == Some(key.stream_index);
            match message.result {
                Ok(Some(result)) => {
                    let gain = 10.0_f64.powf(result.gain_db as f64 / 20.0);
                    if player.resolve_normalize_lookup(message.request, gain) {
                        self.normalize_ui_states.insert(
                            key,
                            NormalizeUiState::OnApplied {
                                gain_db: result.gain_db,
                            },
                        );
                    }
                }
                outcome => {
                    let should_scan = matches!(outcome, Ok(None));
                    let lookup_failed = outcome.is_err();
                    if let Err(error) = outcome {
                        crate::logger::log(format!("normalize lookup failed: {error}"));
                    }
                    // Establish scan suspension before exposing unity to the pump.
                    let matches_request = matches!(
                        player.normalize_track_gain(key.stream_index),
                        crate::video::normalize_gain::NormalizeTrackGain::Pending(Some(request)) if request == message.request
                    );
                    if !matches_request {
                        continue;
                    }
                    self.normalize_ui_states
                        .insert(key.clone(), NormalizeUiState::OnUnmeasured);
                    if lookup_failed {
                        self.normalize_auto_scan_suppressed.insert(key.clone());
                    }
                    #[cfg(windows)]
                    if should_scan
                        && applied
                        && self.normalize_auto_scan_policy_ready(key.fs_idx)
                        && player.intent_playing()
                    {
                        self.start_normalize_scan(key.fs_idx);
                    }
                    if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&key.fs_idx)
                    {
                        player.resolve_normalize_lookup(message.request, 1.0);
                    }
                }
            }
        }
    }

    pub(crate) fn select_video_audio_track(
        &mut self,
        fs_idx: usize,
        stream_index: usize,
    ) -> crate::video::AudioTrackSelectResult {
        let result = match self.fs_cache.get(&fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => player.select_audio_track(stream_index),
            _ => {
                return crate::video::AudioTrackSelectResult {
                    outcome: crate::video::AudioTrackSelectOutcome::Rejected,
                    normalize_unresolved: false,
                };
            }
        };
        if result.outcome == crate::video::AudioTrackSelectOutcome::Rejected {
            return result;
        }
        if result.outcome == crate::video::AudioTrackSelectOutcome::Unchanged {
            if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                if let Some(choice) = player.explicit_unchanged_audio_track_choice() {
                    self.settings
                        .video_audio_track_choices
                        .insert(crate::adjustment_db::normalize_path(player.path()), choice);
                }
            }
        }
        self.cancel_blocking_normalize_scan_for_other_track(fs_idx, stream_index);
        if result.normalize_unresolved {
            self.start_normalize_lookup_for_stream(fs_idx, stream_index);
        }
        result
    }

    pub(crate) fn cycle_video_audio_track(&mut self, fs_idx: usize) -> Option<String> {
        let (stream_index, label) = {
            let FsCacheEntry::Video { player, .. } = self.fs_cache.get(&fs_idx)? else {
                return None;
            };
            let info = player.info()?;
            if info.audio_tracks.len() < 2 {
                return None;
            }
            let selection = player.audio_track_selection()?;
            let current = info
                .audio_tracks
                .iter()
                .position(|track| track.stream_index == selection.desired.stream_index)?;
            let next = &info.audio_tracks[(current + 1) % info.audio_tracks.len()];
            (
                next.stream_index,
                crate::video::audio_track_ui::audio_track_label(
                    next,
                    info.default_audio_stream_index,
                    crate::video::AudioTrackSelectionDisplayState::Applied,
                ),
            )
        };
        let result = self.select_video_audio_track(fs_idx, stream_index);
        (result.outcome != crate::video::AudioTrackSelectOutcome::Rejected).then_some(label)
    }

    #[cfg(windows)]
    pub(crate) fn poll_audio_track_notice_toast(&mut self, fs_idx: usize) {
        if let Some(message) = self
            .take_audio_track_open_notice_toast(fs_idx)
            .or_else(|| self.take_audio_track_failure_toast(fs_idx))
        {
            if self.fs_music_view_active(fs_idx) {
                self.show_feedback_warning(message.to_string());
            } else {
                self.show_native_video_overlay_warning(message.to_string(), false);
            }
        }
    }

    pub(crate) fn take_audio_track_failure_toast(&self, fs_idx: usize) -> Option<&'static str> {
        self.fs_cache.get(&fs_idx).and_then(|entry| match entry {
            FsCacheEntry::Video { player, .. }
                if player.take_audio_track_failure_notification() =>
            {
                Some("音声トラックを切り替えられませんでした")
            }
            _ => None,
        })
    }

    pub(crate) fn take_audio_track_open_notice_toast(&self, fs_idx: usize) -> Option<&'static str> {
        self.fs_cache.get(&fs_idx).and_then(|entry| match entry {
            FsCacheEntry::Video { player, .. }
                if player.take_audio_track_open_notice().is_some() =>
            {
                Some("保存した音声トラックを開けなかったため、既定のトラックで再生します")
            }
            _ => None,
        })
    }

    pub(super) fn cancel_blocking_normalize_scan_for_other_track(
        &mut self,
        fs_idx: usize,
        stream_index: usize,
    ) {
        let should_cancel = self.normalize_state.as_ref().is_some_and(|state| {
            state.owner_context_id == self.projected_viewer_context_id()
                && state.fs_idx == fs_idx
                && state.stream_index != stream_index
                && !state.provisional_applied
                && matches!(
                    self.fs_cache.get(&fs_idx),
                    Some(FsCacheEntry::Video { player, .. }) if player.path() == state.file_path.as_path()
                )
        });
        if !should_cancel {
            return;
        }
        let state = self.normalize_state.take().unwrap();
        state.cancel();
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            if state.was_playing {
                player.set_playing_internal(true, crate::video::InternalContinuation::Normalize);
            }
            player.set_audio_preroll_suspended(false);
        }
        self.normalize_ui_states.insert(
            crate::app::normalize::NormalizeTargetKey::new(
                fs_idx,
                state.file_path,
                state.stream_index,
            ),
            crate::video::normalize_types::NormalizeUiState::OnUnmeasured,
        );
    }

    #[cfg(windows)]
    fn emit_audio_output_binding(
        &self,
        fs_idx: usize,
        reason: &'static str,
        presentation: ViewerPresentation,
    ) {
        if !crate::perf::is_enabled() {
            return;
        }
        let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) else {
            return;
        };
        let Some(stream_id) = player.audio_stream_id() else {
            return;
        };
        let source_key = crate::path_key::normalize_keep_drive(player.path());
        let ui_state = self.normalize_ui_state_for_player(fs_idx);
        let normalize_state = match ui_state {
            crate::video::normalize_types::NormalizeUiState::Off => "off",
            crate::video::normalize_types::NormalizeUiState::OnApplied { .. } => "applied",
            crate::video::normalize_types::NormalizeUiState::ProvisionalApplied { .. } => {
                "provisional"
            }
            crate::video::normalize_types::NormalizeUiState::OnUnmeasured => "unmeasured",
            crate::video::normalize_types::NormalizeUiState::Scanning => "scanning",
        };
        let source_epoch = player.native_source_epoch();
        let native_placement = source_epoch.map(|_| {
            format!(
                "{:?}",
                Self::viewer_presentation_to_native_video_placement(presentation)
            )
        });
        let scan_active = self.normalize_state.as_ref().is_some_and(|state| {
            state.owner_context_id == self.projected_viewer_context_id()
                && state.fs_idx == fs_idx
                && crate::path_key::eq_keep_drive(&state.file_path, player.path())
        });
        crate::perf::event(
            "audio_out",
            "bind",
            Some(&source_key),
            self.input_seq,
            &[
                ("stream_id", serde_json::Value::from(stream_id)),
                (
                    "viewer_context_id",
                    serde_json::Value::from(self.projected_viewer_context_id().serial()),
                ),
                (
                    "window_id",
                    self.detached_viewer_window_id()
                        .map_or(serde_json::Value::Null, serde_json::Value::from),
                ),
                ("fs_idx", serde_json::Value::from(fs_idx as u64)),
                ("reason", serde_json::Value::from(reason)),
                (
                    "presentation",
                    serde_json::Value::from(format!("{presentation:?}")),
                ),
                (
                    "native_placement",
                    native_placement.map_or(serde_json::Value::Null, serde_json::Value::from),
                ),
                (
                    "placement_generation",
                    player
                        .native_committed_generation()
                        .map_or(serde_json::Value::Null, serde_json::Value::from),
                ),
                (
                    "source_epoch",
                    source_epoch.map_or(serde_json::Value::Null, serde_json::Value::from),
                ),
                (
                    "seek_serial",
                    serde_json::Value::from(player.current_seek_serial()),
                ),
                (
                    "engine_state",
                    serde_json::Value::from(player.engine_state_name()),
                ),
                (
                    "intent_playing",
                    serde_json::Value::from(player.intent_playing()),
                ),
                (
                    "playback_speed",
                    serde_json::Value::from(player.playback_speed()),
                ),
                (
                    "normalize_enabled",
                    serde_json::Value::from(self.settings.audio_normalize_enabled),
                ),
                ("normalize_state", serde_json::Value::from(normalize_state)),
                (
                    "normalize_scan_active",
                    serde_json::Value::from(scan_active),
                ),
                (
                    "normalize_target_lufs_milli",
                    serde_json::Value::from(
                        self.settings.clamped_audio_normalize_target_lufs_milli(),
                    ),
                ),
                (
                    "normalize_gain_linear",
                    serde_json::Value::from(player.normalize_gain()),
                ),
                (
                    "normalize_gain_db",
                    serde_json::Value::from(ui_state.applied_gain_db() as f64),
                ),
                (
                    "vst_configured",
                    serde_json::Value::from(!self.settings.vst3_plugins.is_empty()),
                ),
                (
                    "vst_enabled",
                    serde_json::Value::from(self.settings.vst3_enabled),
                ),
                (
                    "vst_bridge_enabled",
                    serde_json::Value::from(self.dsp_bridge.is_enabled()),
                ),
                (
                    "vst_active_slots",
                    serde_json::Value::from(self.dsp_bridge.active_slot_count() as u64),
                ),
            ],
        );
    }

    #[cfg(windows)]
    fn emit_normalize_scan_diagnostic(
        &self,
        fs_idx: usize,
        source_path: &std::path::Path,
        event: &'static str,
        status: &'static str,
        gain_db: Option<f32>,
    ) {
        if !crate::perf::is_enabled() {
            return;
        }
        let source_key = crate::path_key::normalize_keep_drive(source_path);
        let current_player = self.fs_cache.get(&fs_idx).and_then(|entry| match entry {
            FsCacheEntry::Video { player, .. }
                if crate::path_key::eq_keep_drive(player.path(), source_path) =>
            {
                Some(player.as_ref())
            }
            _ => None,
        });
        crate::perf::event(
            "video",
            event,
            Some(&source_key),
            self.input_seq,
            &[
                ("fs_idx", serde_json::Value::from(fs_idx as u64)),
                ("status", serde_json::Value::from(status)),
                (
                    "stream_id",
                    current_player
                        .and_then(crate::video::VideoPlayer::audio_stream_id)
                        .map_or(serde_json::Value::Null, serde_json::Value::from),
                ),
                (
                    "source_epoch",
                    current_player
                        .and_then(crate::video::VideoPlayer::native_source_epoch)
                        .map_or(serde_json::Value::Null, serde_json::Value::from),
                ),
                (
                    "viewer_context_id",
                    serde_json::Value::from(self.projected_viewer_context_id().serial()),
                ),
                (
                    "gain_db",
                    gain_db.map_or(serde_json::Value::Null, |gain| {
                        serde_json::Value::from(gain as f64)
                    }),
                ),
                (
                    "target_lufs_milli",
                    serde_json::Value::from(
                        self.settings.clamped_audio_normalize_target_lufs_milli(),
                    ),
                ),
            ],
        );
    }

    pub(in crate::app) fn clear_native_video_mouse_seek_holds(&mut self, reason: &'static str) {
        if self.native_video_mouse_seek_holds.clear() {
            crate::logger::log(format!(
                "[native-video] mouse seek hold cleared: reason={reason}"
            ));
        }
    }

    #[cfg(windows)]
    fn native_video_mouse_seek_hold_valid(&self, hold: &NativeVideoMouseSeekHold) -> bool {
        if self.projected_viewer_context_id() != hold.context_id
            || self.fullscreen_idx != Some(hold.fs_idx)
            || !self.native_video_view_input_available(hold.fs_idx)
            || self.remote_session_blocks_local_control()
            || self.native_video_parked_live_input_window_id.is_some()
        {
            return false;
        }
        let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&hold.fs_idx) else {
            return false;
        };
        let committed_generation = player.native_committed_generation().unwrap_or(0);
        if player.native_source_epoch() != Some(hold.source_epoch)
            || !Self::native_video_close_generation_is_current(
                hold.input_owner.window_generation,
                committed_generation,
            )
            || player.native_presenter_hidden()
        {
            return false;
        }
        let current_hwnd = match hold.input_owner.window_source {
            crate::video::native_window::NativeVideoWindowSource::Presenter => {
                player.native_presenter_hwnd()
            }
            crate::video::native_window::NativeVideoWindowSource::Hud => player.native_hud_hwnd(),
        };
        if current_hwnd == 0 || current_hwnd != hold.input_owner.receiver_hwnd {
            return false;
        }
        let routing = player.native_overlay_input_routing_snapshot();
        if routing.modal_dialog_active || routing.text_input_active {
            return false;
        }
        self.settings
            .ring_shortcuts
            .mouse_button_profile(crate::ring_shortcut::RingShortcutContext::VideoFullscreen)
            .action(hold.slot)
            == hold.action
    }

    #[cfg(windows)]
    fn arm_native_video_mouse_seek_hold(
        &mut self,
        fs_idx: usize,
        source_epoch: u64,
        event: crate::video::native_window::NativeVideoMouseButtonEvent,
        slot: crate::ring_shortcut::MouseButtonSlot,
        action: crate::ring_shortcut::RingActionId,
        timing: NativeMouseRepeatTiming,
        now: std::time::Instant,
    ) {
        if crate::app::gamepad_input::video_seek_ring_action(&action).is_none() {
            return;
        }
        let hold = NativeVideoMouseSeekHold {
            context_id: self.projected_viewer_context_id(),
            fs_idx,
            slot,
            action,
            input_owner: event.owner,
            source_epoch,
            initial_receipt: event.receipt,
            next_repeat_at: now + timing.initial_delay,
            repeat_interval: timing.interval,
        };
        if self.native_video_mouse_seek_hold_valid(&hold) {
            self.native_video_mouse_seek_holds.put(hold);
        }
    }

    #[cfg(windows)]
    fn release_native_video_mouse_seek_hold(
        &mut self,
        fs_idx: usize,
        source_epoch: u64,
        event: &crate::video::native_window::NativeVideoMouseButtonEvent,
    ) -> bool {
        self.native_video_mouse_seek_holds
            .release(fs_idx, source_epoch, event)
    }

    #[cfg(windows)]
    pub(in crate::app) fn tick_native_video_mouse_seek_holds(
        &mut self,
        ctx: &egui::Context,
        now: std::time::Instant,
    ) -> Option<std::time::Duration> {
        let mut next_delay: Option<std::time::Duration> = None;
        for slot in [
            crate::ring_shortcut::MouseButtonSlot::Back,
            crate::ring_shortcut::MouseButtonSlot::Forward,
        ] {
            let Some(mut hold) = self.native_video_mouse_seek_holds.take(slot) else {
                continue;
            };
            if !self.native_video_mouse_seek_hold_valid(&hold) {
                continue;
            }
            if now < hold.next_repeat_at {
                let delay = hold.next_repeat_at.duration_since(now);
                next_delay = Some(next_delay.map_or(delay, |current| current.min(delay)));
                self.native_video_mouse_seek_holds.put(hold);
                continue;
            }
            let result = self.dispatch_mouse_button(
                ctx,
                hold.slot,
                crate::app::ActionSurface::Viewer,
                "native-video-mouse-hold",
            );
            debug_assert!(
                result.close_results.is_empty(),
                "seek holds cannot dispatch close"
            );
            if result.dispatched_action.as_ref() != Some(&hold.action) {
                continue;
            }
            if result.navigation.is_some() {
                self.mouse_ring_nav = result.navigation.map(Box::new);
            }
            // Never replay missed ticks as a burst. One frame performs at most one
            // action per button and schedules the next deadline from this observation.
            crate::mouse_seek_debug::log_app_mouse_hold_repeat(
                hold.initial_receipt,
                match hold.slot {
                    crate::ring_shortcut::MouseButtonSlot::Back => "back",
                    crate::ring_shortcut::MouseButtonSlot::Forward => "forward",
                    crate::ring_shortcut::MouseButtonSlot::Middle => "middle",
                },
                hold.action.as_str(),
            );
            hold.next_repeat_at = now + hold.repeat_interval;
            let delay = hold.repeat_interval;
            next_delay = Some(next_delay.map_or(delay, |current| current.min(delay)));
            self.native_video_mouse_seek_holds.put(hold);
        }
        next_delay
    }

    #[cfg(windows)]
    pub(crate) fn sync_native_video_grade(&mut self) {
        let Some(fs_idx) = self.fullscreen_idx else {
            return;
        };
        let grade = self.creative_lut_library.video_snapshot(
            &self.settings.creative_luts,
            &self.settings.video_adjustments,
            &self.settings.video_preset_slots,
        );
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            player.set_native_video_grade(grade);
        }
    }

    #[cfg(windows)]
    pub(crate) fn save_video_adjust_slot(&mut self, slot_idx: usize) {
        if slot_idx >= self.settings.video_preset_slots.slots.len() {
            return;
        }

        let existing_name = self.settings.video_preset_slots.slots[slot_idx]
            .as_ref()
            .map(|slot| slot.name.trim().to_string())
            .filter(|name| !name.is_empty());
        let key_label = crate::adjustment::slot_key_label(slot_idx);
        let name = existing_name.unwrap_or_else(|| format!("Slot {key_label}"));
        self.settings.video_preset_slots.slots[slot_idx] =
            Some(crate::creative_lut::VideoPresetSlot {
                name: name.clone(),
                adjustments: self.settings.video_adjustments.clone(),
            });
        self.sync_native_video_grade();
        self.settings.save();
        self.show_feedback_toast(format!("[動画スロット{key_label}: {name} 保存]"));
    }

    #[cfg(windows)]
    pub(crate) fn load_video_adjust_slot(&mut self, slot_idx: usize) {
        if slot_idx >= self.settings.video_preset_slots.slots.len() {
            return;
        }

        let key_label = crate::adjustment::slot_key_label(slot_idx);
        let Some(slot) = self.settings.video_preset_slots.slots[slot_idx].clone() else {
            self.show_feedback_warning(format!("[動画スロット{key_label} は空です]"));
            return;
        };
        self.settings.video_adjustments = slot.adjustments;
        self.settings.video_adjustments.sanitize();
        self.sync_native_video_grade();
        self.settings.save();
        self.show_feedback_toast(format!("[動画スロット{key_label}: {}]", slot.name));
    }

    #[cfg(windows)]
    pub(crate) fn dispatch_video_adjust_slot_key(
        &mut self,
        ctx: &egui::Context,
        slot_idx: usize,
        source: VideoAdjustSlotInputSource,
    ) {
        self.load_video_adjust_slot(slot_idx);
        self.request_native_video_hud_repaint(ctx);
        crate::logger::log(format!(
            "[video-adjust-slot] load source={} slot={} slot_idx={slot_idx}",
            source.as_str(),
            slot_idx + 1,
        ));
    }

    #[cfg(windows)]
    fn video_mtime_secs(path: &std::path::Path) -> i64 {
        crate::video::tile_thumbnails::video_mtime_secs_for_resume_thumb(path)
    }

    #[cfg(windows)]
    fn format_navigation_preview_time(secs: f64) -> String {
        let secs = secs.max(0.0).round() as u64;
        let h = secs / 3600;
        let m = (secs % 3600) / 60;
        let s = secs % 60;
        if h > 0 {
            format!("{h}:{m:02}:{s:02}")
        } else {
            format!("{m}:{s:02}")
        }
    }

    #[cfg(windows)]
    fn lookup_video_resume_preview_thumbnail(
        &mut self,
        path: &std::path::Path,
    ) -> Option<crate::video::native_presenter::NativeOverlayTileThumbnail> {
        let key = crate::adjustment_db::normalize_path(path);
        let pts = *self
            .settings
            .video_resume_positions
            .get(&key)?
            .stored_secs();
        if !pts.is_finite() || pts < super::VIDEO_RESUME_MIN_POSITION_SECS {
            return None;
        }
        let timestamp_ms = (pts * 1000.0).round() as i64;
        let video_mtime = Self::video_mtime_secs(path);
        let min_tile_w = crate::settings::VIDEO_RESUME_PREVIEW_EXTRACT_WIDTH;
        if let Some(pos) = self.video_resume_preview_cache.iter().position(|entry| {
            entry.path_key == key
                && entry.timestamp_ms == timestamp_ms
                && entry.video_mtime == video_mtime
                && entry.min_tile_w == min_tile_w
        }) {
            let entry = self.video_resume_preview_cache.remove(pos)?;
            let thumbnail = entry.thumbnail.clone();
            self.video_resume_preview_cache.push_front(entry);
            return Some(thumbnail);
        }
        let cache = self.video_tile_cache.as_ref()?;
        let (cached_timestamp_ms, webp) =
            cache.lookup_resume_webp(path, video_mtime, min_tile_w)?;
        if cached_timestamp_ms != timestamp_ms {
            return None;
        }
        let (width, height, rgba) = crate::catalog::decode_thumb_to_rgba(&webp)?;
        let thumbnail = crate::video::native_presenter::NativeOverlayTileThumbnail {
            target_secs: pts,
            width,
            height,
            rgba: std::sync::Arc::new(rgba),
        };
        self.video_resume_preview_cache
            .push_front(VideoResumePreviewCacheEntry {
                path_key: key,
                timestamp_ms,
                video_mtime,
                min_tile_w,
                thumbnail: thumbnail.clone(),
            });
        while self.video_resume_preview_cache.len() > VIDEO_RESUME_PREVIEW_SESSION_CACHE_CAP {
            self.video_resume_preview_cache.pop_back();
        }
        Some(thumbnail)
    }

    #[cfg(windows)]
    fn native_video_navigation_preview_for_path(
        &mut self,
        path: &std::path::Path,
    ) -> crate::video::native_presenter::NativeOverlayNavigationPreview {
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("video")
            .to_string();
        let thumbnail = self.lookup_video_resume_preview_thumbnail(path);
        let subtitle = if let Some(thumbnail) = thumbnail.as_ref() {
            format!(
                "保存済み位置 {} を表示中 - 再生準備中...",
                Self::format_navigation_preview_time(thumbnail.target_secs)
            )
        } else {
            "プレビュー未保存 - 再生準備中...".to_string()
        };
        crate::video::native_presenter::NativeOverlayNavigationPreview {
            file_name,
            subtitle,
            thumbnail,
        }
    }

    #[cfg(windows)]
    pub(super) fn defer_native_video_open_if_decoder_busy(
        &mut self,
        idx: usize,
        path: &std::path::Path,
        from_grid: FsGridOpenIntent,
        autoplay_override: Option<bool>,
        ignore_resume: bool,
    ) -> bool {
        if !self.settings.video_hw_decode {
            return false;
        }
        let max_live_video_decode_threads = crate::video::decoder::MAX_LIVE_VIDEO_DECODE_THREADS;
        let live_decoders = crate::video::decoder::LIVE_VIDEO_DECODE_THREADS
            .load(std::sync::atomic::Ordering::Acquire);
        if live_decoders < max_live_video_decode_threads {
            return false;
        }

        let now = std::time::Instant::now();
        self.native_video_open_pending = Some(NativeVideoOpenPending {
            last_declined: None,
            idx,
            path: path.to_path_buf(),
            from_grid,
            playback_origin: crate::video::PlaybackStartOrigin::NewSource,
            autoplay_override,
            ignore_resume,
            wait_for_detached_host: false,
            requested_at: now,
            deadline: now + std::time::Duration::from_secs(10),
            input_seq: self.input_seq,
            owner_context_id: self.projected_viewer_context_id(),
        });
        crate::logger::log(format!(
            "[native-video] defer regular open: idx={idx} live_video_decode_threads={live_decoders} max={max_live_video_decode_threads}"
        ));
        if crate::perf::is_enabled() {
            crate::perf::event(
                "native_video",
                "regular_open_deferred",
                None,
                self.input_seq,
                &[
                    ("idx", serde_json::Value::from(idx as i64)),
                    (
                        "live_video_decode_threads",
                        serde_json::Value::from(live_decoders as i64),
                    ),
                    (
                        "max",
                        serde_json::Value::from(max_live_video_decode_threads as i64),
                    ),
                ],
            );
        }
        true
    }

    #[cfg(windows)]
    pub(super) fn defer_native_video_open_until_detached_host(
        &mut self,
        idx: usize,
        path: &std::path::Path,
        from_grid: FsGridOpenIntent,
        autoplay_override: Option<bool>,
        ignore_resume: bool,
    ) -> bool {
        let now = std::time::Instant::now();
        self.native_video_open_pending = Some(NativeVideoOpenPending {
            last_declined: None,
            idx,
            path: path.to_path_buf(),
            from_grid,
            playback_origin: crate::video::PlaybackStartOrigin::NewSource,
            autoplay_override,
            ignore_resume,
            wait_for_detached_host: true,
            requested_at: now,
            deadline: now + std::time::Duration::from_secs(10),
            input_seq: self.input_seq,
            owner_context_id: self.projected_viewer_context_id(),
        });
        crate::logger::log(format!(
            "[native-video] defer regular open until detached host is ready: idx={idx}"
        ));
        true
    }

    /// 見送り理由を、**理由が変わったときだけ**記録する。毎フレーム出すとログが埋まり、
    /// 出さないと「静かに止まった」が観測できない。判断には使わない記録専用の経路。
    #[cfg(windows)]
    fn log_native_video_open_pending_declined(&mut self, reason: &'static str, detail: String) {
        let Some(pending) = self.native_video_open_pending.as_mut() else {
            return;
        };
        if pending.last_declined == Some(reason) {
            return;
        }
        pending.last_declined = Some(reason);
        crate::logger::log(format!(
            "[native-video] deferred regular open waiting: reason={reason} {detail}"
        ));
    }

    /// 保留中の regular open を破棄し、**理由を残す**。破棄そのものは正常な経路が複数あるが、
    /// 無言だと「動画が始まらないまま黒いウィンドウが残った」ときにどれが効いたのか分からない。
    #[cfg(windows)]
    pub(crate) fn clear_native_video_open_pending(&mut self, reason: &'static str) {
        let Some(pending) = self.native_video_open_pending.take() else {
            return;
        };
        crate::logger::log(format!(
            "[native-video] clear deferred regular open: reason={reason} idx={} owner={:?}",
            pending.idx, pending.owner_context_id
        ));
    }

    #[cfg(windows)]
    pub(super) fn poll_native_video_open_pending(&mut self, ctx: &egui::Context) {
        self.poll_native_video_open_pending_with_readiness(
            ctx,
            |app| app.detached_viewer_video_host_ready(),
            || {
                crate::video::decoder::LIVE_VIDEO_DECODE_THREADS
                    .load(std::sync::atomic::Ordering::Acquire)
            },
            |app, idx, open_intent| app.start_fs_load_for_media_request(idx, open_intent),
        );
    }

    #[cfg(windows)]
    pub(in crate::app) fn poll_native_video_open_pending_with_readiness(
        &mut self,
        ctx: &egui::Context,
        detached_host_ready: impl FnOnce(&Self) -> bool,
        live_decoder_count: impl FnOnce() -> usize,
        resume_open: impl FnOnce(&mut Self, usize, FsGridOpenIntent),
    ) {
        let Some(pending) = self.native_video_open_pending.as_ref() else {
            return;
        };
        let current_owner = self.projected_viewer_context_id();
        if pending.owner_context_id != current_owner {
            let pending_owner = pending.owner_context_id;
            let declined_idx = pending.idx;
            self.log_native_video_open_pending_declined(
                "owner_mismatch",
                format!(
                    "idx={declined_idx} pending_owner={pending_owner:?} \
                     projected_owner={current_owner:?}"
                ),
            );
            return;
        }
        let idx = pending.idx;
        let path = pending.path.clone();
        let from_grid = pending.from_grid;
        let playback_origin = pending.playback_origin;
        let autoplay_override = pending.autoplay_override;
        let ignore_resume = pending.ignore_resume;
        let wait_for_detached_host = pending.wait_for_detached_host;
        let requested_at = pending.requested_at;
        let deadline = pending.deadline;
        let input_seq = pending.input_seq;
        let owner_context_id = pending.owner_context_id;
        let parked_live_window_id = self
            .viewer_context_window(owner_context_id)
            .filter(|window_id| self.detached_window_state_is_parked_live(*window_id));

        let fullscreen_moved = self.fullscreen_idx != Some(idx);
        let item_changed = !matches!(self.items.get(idx), Some(GridItem::Video(p)) if p == &path);
        let already_cached = self.fs_cache.contains_key(&idx);
        if fullscreen_moved || item_changed || already_cached {
            // 破棄そのものは正常な経路 (別の項目へ移った / 既に開けた) だが、**どれが効いたのか**を
            // 残さないと「黒いウィンドウのまま何も起きない」を後から説明できない。
            crate::logger::log(format!(
                "[native-video] drop deferred regular open: idx={idx} \
                 fullscreen_moved={fullscreen_moved} item_changed={item_changed} \
                 already_cached={already_cached} fullscreen_idx={:?} items_len={}",
                self.fullscreen_idx,
                self.items.len()
            ));
            self.native_video_open_pending = None;
            return;
        }

        let now = std::time::Instant::now();
        if wait_for_detached_host && !detached_host_ready(self) {
            if now >= deadline {
                self.native_video_open_pending = None;
                crate::logger::log(format!(
                    "[native-video] detached host wait timeout: idx={idx} waited_ms={:.1}",
                    requested_at.elapsed().as_secs_f64() * 1000.0
                ));
                self.show_feedback_error(
                    "別ウィンドウの準備に失敗したため動画を開けませんでした".to_string(),
                );
                if let Some(window_id) = parked_live_window_id {
                    self.request_parked_live_media_close_after_poll(
                        window_id,
                        "parked_native_open_host_timeout",
                    );
                    ctx.request_repaint();
                    return;
                }
                self.close_fullscreen();
                ctx.request_repaint();
            } else {
                self.log_native_video_open_pending_declined(
                    "host_not_ready",
                    format!(
                        "idx={idx} remaining_ms={:.1}",
                        deadline.saturating_duration_since(now).as_secs_f64() * 1000.0
                    ),
                );
                ctx.request_repaint_after(
                    deadline
                        .saturating_duration_since(now)
                        .min(std::time::Duration::from_millis(16)),
                );
            }
            return;
        }

        let max_live_video_decode_threads = crate::video::decoder::MAX_LIVE_VIDEO_DECODE_THREADS;
        let live_decoders = live_decoder_count();
        if live_decoders < max_live_video_decode_threads {
            self.native_video_open_pending = None;
            self.fs_video_open_autoplay_override = autoplay_override;
            self.fs_video_open_ignore_resume_once = ignore_resume;
            crate::logger::log(format!(
                "[native-video] resume deferred regular open: idx={idx} waited_ms={:.1} live_video_decode_threads={live_decoders}",
                requested_at.elapsed().as_secs_f64() * 1000.0
            ));
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "native_video",
                    "regular_open_deferred_start",
                    None,
                    input_seq,
                    &[
                        ("idx", serde_json::Value::from(idx as i64)),
                        (
                            "wait_ms",
                            serde_json::Value::from(requested_at.elapsed().as_secs_f64() * 1000.0),
                        ),
                        (
                            "live_video_decode_threads",
                            serde_json::Value::from(live_decoders as i64),
                        ),
                    ],
                );
            }
            resume_open(self, idx, from_grid);
            self.register_media_playback_origin(idx, playback_origin);
            ctx.request_repaint();
            return;
        }

        if now >= deadline {
            self.native_video_open_pending = None;
            crate::logger::log(format!(
                "[native-video] deferred regular open timeout: idx={idx} waited_ms={:.1} live_video_decode_threads={live_decoders}",
                requested_at.elapsed().as_secs_f64() * 1000.0
            ));
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "native_video",
                    "regular_open_deferred_timeout",
                    None,
                    input_seq,
                    &[
                        ("idx", serde_json::Value::from(idx as i64)),
                        (
                            "wait_ms",
                            serde_json::Value::from(requested_at.elapsed().as_secs_f64() * 1000.0),
                        ),
                        (
                            "live_video_decode_threads",
                            serde_json::Value::from(live_decoders as i64),
                        ),
                    ],
                );
            }
            self.show_feedback_error("前の動画デコード終了待ちがタイムアウトしました".to_string());
            if let Some(window_id) = parked_live_window_id {
                self.request_parked_live_media_close_after_poll(
                    window_id,
                    "parked_native_open_decoder_timeout",
                );
                ctx.request_repaint();
                return;
            }
            self.close_fullscreen();
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(
                deadline
                    .saturating_duration_since(now)
                    .min(std::time::Duration::from_millis(100)),
            );
        }
    }

    #[cfg(windows)]
    pub(crate) fn detached_video_host_switch_pending(&self) -> bool {
        self.video_presentation_transition.awaiting_detached_host()
    }

    #[cfg(windows)]
    pub(crate) fn switch_native_video_viewer_presentation(
        &mut self,
        target_presentation: ViewerPresentation,
        activate_on_show: bool,
    ) {
        let _ =
            self.request_native_video_viewer_presentation(target_presentation, activate_on_show);
    }

    #[cfg(windows)]
    pub(super) fn request_native_video_f12_presentation(
        &mut self,
        target: ViewerPresentation,
    ) -> Option<u64> {
        if target == self.viewer_presentation
            && !self.video_presentation_transition.is_transitioning()
        {
            // A same-host F12 change still explicitly changes the reader's independence.
            let independent = self.explicit_presentation_is_independent(target);
            self.commit_viewer_session(target, independent, "native_f12_same_host");
            if let Some(id) = self.detached_viewer_window_id() {
                self.update_detached_window_runtime_flags(id, !independent, "native_f12_same_host");
            }
            None
        } else {
            let request = self.request_native_video_viewer_presentation(target, true)?;
            let independent = self.explicit_presentation_is_independent(target);
            self.video_presentation_transition
                .set_target_independent(request, independent);
            if target == self.viewer_presentation {
                // A reversal can cancel its native work and go straight to Stable.
                // Its unchanged host already exists, so F12 can commit this part now.
                self.commit_viewer_session(target, independent, "native_f12_reversed_to_current");
                if let Some(id) = self.detached_viewer_window_id() {
                    self.update_detached_window_runtime_flags(
                        id,
                        !independent,
                        "native_f12_reversed_to_current",
                    );
                }
            }
            Some(request)
        }
    }

    #[cfg(windows)]
    pub(crate) fn request_native_video_viewer_presentation(
        &mut self,
        target_presentation: ViewerPresentation,
        activate_on_show: bool,
    ) -> Option<u64> {
        let idx = self.native_video_presentation_switch_source()?;
        if !matches!(self.fs_cache.get(&idx), Some(FsCacheEntry::Video { .. })) {
            return None;
        }
        let target_detached_window_id = (target_presentation == ViewerPresentation::DetachedWindow)
            .then(|| self.ensure_detached_viewer_window_id());
        if target_presentation != ViewerPresentation::Fullscreen && self.show_vst3_manager {
            self.toggle_native_video_vst3_gui();
        }
        self.video_presentation_transition
            .sync_stable(self.viewer_presentation);
        let (outgoing_presenter_hwnd, outgoing_hud_hwnd) = match self.fs_cache.get(&idx) {
            Some(FsCacheEntry::Video { player, .. }) => {
                (player.native_presenter_hwnd(), player.native_hud_hwnd())
            }
            _ => (0, 0),
        };
        let current_detached = (self.viewer_presentation == ViewerPresentation::DetachedWindow)
            .then(|| self.current_detached_host_lease())
            .flatten();
        let target_detached = target_detached_window_id
            .map(|window_id| self.detached_host_lease_for_window_id(window_id));
        self.clear_native_video_mouse_seek_holds("placement_replace");
        let request_id = self.video_presentation_transition.request_transition(
            target_presentation,
            activate_on_show,
            false,
            outgoing_presenter_hwnd,
            current_detached,
            target_detached,
        );
        let probe_host = if target_presentation == ViewerPresentation::DetachedWindow {
            target_detached
                .and_then(|lease| lease.host)
                .or_else(|| current_detached.and_then(|lease| lease.host))
                .map_or(0, |claim| claim.hwnd)
        } else {
            0
        };
        let probe_backdrop = (target_presentation == ViewerPresentation::Fullscreen)
            .then_some(self.fs_viewport_virtual_desktop_synced_hwnd)
            .unwrap_or(0);
        crate::presentation_observer::begin_transition(
            request_id,
            Self::presentation_probe_target(target_presentation),
            crate::presentation_observer::KnownWindows {
                main: self.main_hwnd.unwrap_or(0) as u64,
                host: probe_host,
                presenter: outgoing_presenter_hwnd,
                backdrop: probe_backdrop,
                hud: outgoing_hud_hwnd,
            },
        );
        Some(request_id)
    }

    #[cfg(windows)]
    fn presentation_probe_target(
        presentation: ViewerPresentation,
    ) -> crate::presentation_observer::TransitionTarget {
        match presentation {
            ViewerPresentation::MainWindow => crate::presentation_observer::TransitionTarget::Main,
            ViewerPresentation::Fullscreen => {
                crate::presentation_observer::TransitionTarget::Fullscreen
            }
            ViewerPresentation::DetachedWindow => {
                crate::presentation_observer::TransitionTarget::Detached
            }
        }
    }

    #[cfg(windows)]
    pub(crate) fn sync_detached_video_child_presenter_rect(&mut self) -> bool {
        let Some(idx) = self.fullscreen_idx else {
            return false;
        };
        if !self.viewer_session_is_detached()
            || self.viewer_presentation != ViewerPresentation::DetachedWindow
            || !matches!(self.items.get(idx), Some(GridItem::Video(_)))
            || self.video_presentation_transition.is_transitioning()
        {
            return false;
        }
        if self.video_audio_mode_hides_native_presenter_for(idx) {
            return true;
        }
        if !self.detached_video_current_host_geometry_settled()
            || !self.detached_viewer_video_host_ready()
        {
            return false;
        }
        self.request_native_video_viewer_presentation(ViewerPresentation::DetachedWindow, false)
            .is_some()
    }

    #[cfg(windows)]
    pub(super) fn poll_video_presentation_transition(
        &mut self,
        ctx: &egui::Context,
    ) -> Option<super::DetachedCloseOwner> {
        self.video_presentation_transition
            .sync_stable(self.viewer_presentation);
        if let Some(lease) = self.video_presentation_transition.awaited_detached_lease()
            && let Some(claim) = self.detached_host_claim_for_lease(lease)
        {
            let request_id = self.video_presentation_transition.request_id().unwrap();
            self.video_presentation_transition
                .dispatch(super::PresentationTransitionEvent::HostReady { request_id, claim });
        }
        self.video_presentation_transition.drive();
        let result = self.execute_video_presentation_transition_effects_owned(ctx);
        if self.video_presentation_transition.is_transitioning() {
            ctx.request_repaint();
        } else {
            crate::presentation_observer::finish_transition();
        }
        result.detached_close_owner
    }

    #[cfg(windows)]
    fn log_presentation_transition_effect(
        request_id: u64,
        target: ViewerPresentation,
        effect: &str,
        hwnd: u64,
    ) {
        crate::logger::log(format!(
            "[presentation-transition] id={request_id} target={target:?} effect={effect} hwnd=0x{hwnd:x}"
        ));
    }

    #[cfg(windows)]
    pub(super) fn execute_video_presentation_transition_effects(
        &mut self,
        ctx: &egui::Context,
    ) -> PresentationEffectsOutcome {
        self.execute_video_presentation_transition_effects_owned(ctx)
            .outcome
    }

    #[cfg(windows)]
    pub(super) fn execute_video_presentation_transition_effects_owned(
        &mut self,
        ctx: &egui::Context,
    ) -> NativePresentationCloseResult {
        let mut outcome = NativePresentationCloseResult::default();
        loop {
            let effects = self.video_presentation_transition.take_effects();
            if effects.is_empty() {
                break;
            }
            for effect in effects {
                match effect {
                    super::PresentationTransitionEffect::PrepareNative { request, host } => {
                        let Some(idx) = self.native_video_presentation_switch_source() else {
                            self.video_presentation_transition.dispatch(
                                super::PresentationTransitionEvent::NativeFailed {
                                    request_id: request.id,
                                },
                            );
                            continue;
                        };
                        let Some((placement, rect, owner_hwnd)) =
                            self.native_video_target_for_host_claim(request.target, host)
                        else {
                            if let Some(claim) = host {
                                self.video_presentation_transition.dispatch(
                                    super::PresentationTransitionEvent::HostUnavailable {
                                        request_id: request.id,
                                        claim,
                                    },
                                );
                            } else {
                                self.video_presentation_transition.dispatch(
                                    super::PresentationTransitionEvent::NativeFailed {
                                        request_id: request.id,
                                    },
                                );
                            }
                            continue;
                        };
                        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&idx) {
                            player.prepare_native_placement(
                                request.id,
                                placement,
                                owner_hwnd,
                                rect,
                                request.activate
                                    && request.target != ViewerPresentation::DetachedWindow,
                                host.map(|claim| self.native_chrome_host_for_claim(claim)),
                            );
                        } else if let Some(pending) = self.native_video_source_swap_pending.as_ref()
                        {
                            pending.native_output.prepare_placement(
                                request.id,
                                placement,
                                owner_hwnd,
                                rect,
                                request.activate
                                    && request.target != ViewerPresentation::DetachedWindow,
                                host.map(|claim| self.native_chrome_host_for_claim(claim)),
                            );
                        } else {
                            self.video_presentation_transition.dispatch(
                                super::PresentationTransitionEvent::NativeFailed {
                                    request_id: request.id,
                                },
                            );
                        }
                    }
                    super::PresentationTransitionEffect::PublishNative { request, candidate } => {
                        if let Some(idx) = self.native_video_presentation_switch_source()
                            && let Some(FsCacheEntry::Video { player, .. }) =
                                self.fs_cache.get(&idx)
                        {
                            player.commit_native_placement(request.id, candidate.native_generation);
                        } else if let Some(pending) = self.native_video_source_swap_pending.as_ref()
                        {
                            pending
                                .native_output
                                .commit_placement(request.id, candidate.native_generation);
                        } else {
                            self.video_presentation_transition
                                .dispatch(super::PresentationTransitionEvent::TerminalClose);
                        }
                    }
                    super::PresentationTransitionEffect::AbortNative {
                        request_id,
                        candidate_hwnd: _,
                    } => {
                        if let Some(idx) = self.native_video_presentation_switch_source()
                            && let Some(FsCacheEntry::Video { player, .. }) =
                                self.fs_cache.get(&idx)
                        {
                            player.abort_native_placement(request_id);
                        } else if let Some(pending) = self.native_video_source_swap_pending.as_ref()
                        {
                            pending.native_output.abort_placement(request_id);
                        } else {
                            self.video_presentation_transition.dispatch(
                                super::PresentationTransitionEvent::NativeAborted { request_id },
                            );
                        }
                    }
                    super::PresentationTransitionEffect::RetireOutgoing { request, candidate } => {
                        if let Some(idx) = self.native_video_presentation_switch_source()
                            && let Some(FsCacheEntry::Video { player, .. }) =
                                self.fs_cache.get(&idx)
                        {
                            player.retire_native_placement(request.id, candidate.native_generation);
                        } else if let Some(pending) = self.native_video_source_swap_pending.as_ref()
                        {
                            pending
                                .native_output
                                .retire_placement(request.id, candidate.native_generation);
                        } else {
                            self.video_presentation_transition
                                .dispatch(super::PresentationTransitionEvent::TerminalClose);
                        }
                    }
                    effect => {
                        let result = self.execute_video_presentation_host_effect_owned(ctx, effect);
                        if result.outcome == PresentationEffectsOutcome::ClosedFullscreen {
                            outcome.outcome = result.outcome;
                            if let Some(owner) = result.detached_close_owner {
                                debug_assert!(
                                    outcome
                                        .detached_close_owner
                                        .is_none_or(|known| known == owner)
                                );
                                outcome.detached_close_owner = Some(owner);
                            }
                        }
                    }
                }
            }
        }
        outcome
    }

    #[cfg(windows)]
    fn detached_window_id_for_presentation_request(
        &self,
        request: super::presentation_transition::PresentationRequest,
    ) -> Option<u64> {
        use super::presentation_transition::DetachedTargetLease;
        match request.target_detached {
            DetachedTargetLease::Candidate(lease)
            | DetachedTargetLease::KeepLive(lease)
            | DetachedTargetLease::Transferred(lease) => Some(lease.session.window_id),
            DetachedTargetLease::None => self.active_detached_hwnd_window_id(),
        }
    }

    #[cfg(all(test, windows))]
    pub(crate) fn execute_video_presentation_host_effect(
        &mut self,
        ctx: &egui::Context,
        effect: super::PresentationTransitionEffect,
    ) -> PresentationEffectsOutcome {
        self.execute_video_presentation_host_effect_owned(ctx, effect)
            .outcome
    }

    #[cfg(windows)]
    pub(crate) fn execute_video_presentation_host_effect_owned(
        &mut self,
        ctx: &egui::Context,
        effect: super::PresentationTransitionEffect,
    ) -> NativePresentationCloseResult {
        let mut outcome = NativePresentationCloseResult::default();
        match effect {
            super::PresentationTransitionEffect::SetHostVisible { request, hwnd } => {
                Self::log_presentation_transition_effect(
                    request.id,
                    request.target,
                    "Visible",
                    hwnd,
                );
                let viewport_id = self.fullscreen_viewport_id();
                let maximized = request.target == super::ViewerPresentation::DetachedWindow
                    && self.active_detached_viewport_maximized_on_visible_commit();
                if request.target == super::ViewerPresentation::DetachedWindow {
                    if let Some(window_id) =
                        self.detached_window_id_for_presentation_request(request)
                    {
                        self.request_detached_window_visibility(
                            ctx,
                            window_id,
                            true,
                            Some(maximized),
                            false,
                        );
                    } else {
                        self.send_detached_viewport_visible_commit(ctx, viewport_id, maximized);
                    }
                } else {
                    ctx.send_viewport_cmd_to(viewport_id, egui::ViewportCommand::Visible(true));
                }
                crate::presentation_observer::observe_viewport_command_for_transition(
                    request.id,
                    Self::presentation_probe_target(request.target),
                    crate::presentation_observer::WindowAction::Visible,
                    crate::presentation_observer::WindowRole::Host,
                    hwnd,
                    "transition_owner",
                    format!("value=true maximized={maximized}"),
                );
            }
            super::PresentationTransitionEffect::FocusHost { request, hwnd } => {
                Self::log_presentation_transition_effect(request.id, request.target, "Focus", hwnd);
                if request.target == super::ViewerPresentation::DetachedWindow
                    && let Some(window_id) =
                        self.detached_window_id_for_presentation_request(request)
                {
                    self.request_detached_window_visibility(ctx, window_id, true, None, true);
                } else {
                    ctx.send_viewport_cmd_to(
                        self.fullscreen_viewport_id(),
                        egui::ViewportCommand::Focus,
                    );
                }
                crate::presentation_observer::observe_viewport_command_for_transition(
                    request.id,
                    Self::presentation_probe_target(request.target),
                    crate::presentation_observer::WindowAction::Focus,
                    crate::presentation_observer::WindowRole::Host,
                    hwnd,
                    "transition_owner",
                    "viewport_command=Focus",
                );
            }
            super::PresentationTransitionEffect::DestroyHost {
                request_id,
                target,
                lease,
                hwnd,
            } => {
                Self::log_presentation_transition_effect(request_id, target, "Destroy", hwnd);
                self.retire_terminal_detached_viewport_identity(
                    lease.window_id,
                    "video_presentation_transition_destroy_host",
                );
                ctx.request_repaint();
                crate::presentation_observer::observe_viewport_command_for_transition(
                    request_id,
                    Self::presentation_probe_target(target),
                    crate::presentation_observer::WindowAction::Destroy,
                    crate::presentation_observer::WindowRole::Host,
                    hwnd,
                    "transition_owner",
                    "desired_output=removed",
                );
            }
            super::PresentationTransitionEffect::ApplyPresentation {
                request,
                candidate_generation,
            } => {
                let source_idx = self.native_video_presentation_switch_source();
                if let Some(idx) = source_idx {
                    self.bump_native_video_committed_generation(idx, candidate_generation);
                }
                let independent = request
                    .target_independent
                    .unwrap_or(self.detached_viewer_independent_active);
                self.apply_video_session_switched(request.target, independent);
                if let Some(idx) = source_idx {
                    self.emit_audio_output_binding(idx, "placement_switched", request.target);
                }
                if request.announce_main_hint
                    && request.target != ViewerPresentation::DetachedWindow
                {
                    self.show_media_window_main_hint_toast();
                }
            }
            super::PresentationTransitionEffect::CloseDetachedSession { lease, cause, .. } => {
                self.close_active_detached_session_exact_with_cause(
                    lease,
                    "video_presentation_transition_non_detached",
                    cause,
                );
            }
            super::PresentationTransitionEffect::TerminalSessionClose {
                metadata_boundary,
                close_owner,
                ..
            } => {
                // ここで通常の teardown まで走る。呼び出し側が「まだ閉じていない」と
                // 判断して二度目を呼ぶと、初回 close が整えた状態を巻き戻す。
                match metadata_boundary {
                    super::FsMetadataBoundary::Manual => self.close_fullscreen_content(),
                    boundary @ super::FsMetadataBoundary::BookAppend(_) => {
                        self.close_fullscreen_now_with_metadata_boundary(boundary)
                    }
                    super::FsMetadataBoundary::RatingMembership => self
                        .close_fullscreen_now_with_metadata_boundary(
                            super::FsMetadataBoundary::RatingMembership,
                        ),
                }
                outcome.outcome = PresentationEffectsOutcome::ClosedFullscreen;
                outcome.detached_close_owner = close_owner;
            }
            super::PresentationTransitionEffect::SetZOrderRecoveryPermit(permitted) => {
                if let Some(idx) = self.native_video_presentation_switch_source()
                    && let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&idx)
                {
                    player.set_z_order_recovery_permit(permitted);
                } else if let Some(pending) = self.native_video_source_swap_pending.as_ref() {
                    pending.native_output.set_z_order_recovery_permit(permitted);
                }
            }
            super::PresentationTransitionEffect::PrepareNative { .. }
            | super::PresentationTransitionEffect::PublishNative { .. }
            | super::PresentationTransitionEffect::AbortNative { .. }
            | super::PresentationTransitionEffect::RetireOutgoing { .. } => unreachable!(),
        }
        outcome
    }

    /// detached 動画再生中に host HWND が変わったとき、presenter child を現 host へ
    /// 再親付けするための一連の仕組み (host capture race 対策)。detached の egui viewport は
    /// 切替 (main⇔detached) をまたぐと OS window (host HWND) が作り直されることがあり、旧
    /// host の子として残った presenter child (WS_CHILD) が旧 host 破棄で道連れ死 → WM_QUIT →
    /// presenter 終了 → 再生終了 という既存バグを、**常に現在の detached host へ追従させる**
    /// ことで防ぐ。
    ///
    /// detached 動画が現在の presentation か、または切替中の target になっているか。
    /// host resync の適用可否判定に使う。**切替中 (target=DetachedWindow) も含める**のが
    /// 肝で、initial main→detached の switch 進行中に host が変わったケースも取りこぼさない。
    #[cfg(windows)]
    pub(crate) fn detached_video_presentation_active_or_targeted(&self) -> bool {
        let is_video = self
            .fullscreen_idx
            .map(|idx| matches!(self.items.get(idx), Some(GridItem::Video(_))))
            .unwrap_or(false);
        if !is_video {
            return false;
        }
        matches!(self.viewer_presentation, ViewerPresentation::DetachedWindow)
            || (self.video_presentation_transition.is_transitioning()
                && self.video_presentation_transition.target()
                    == ViewerPresentation::DetachedWindow)
    }

    /// Inc 7 (動画→音声モード): この動画の native presenter は hidden のまま保持され、
    /// egui の音楽ビューが表示の責務を持つ。VST ホスト表示中だけは presenter を
    /// intentionally un-hide して使うため、通常の native presenter 経路へ戻す。
    #[cfg(windows)]
    pub(crate) fn video_audio_mode_hides_native_presenter_for(&self, fs_idx: usize) -> bool {
        self.video_audio_mode == Some(fs_idx) && !self.video_audio_vst_active_for(fs_idx)
    }

    #[cfg(windows)]
    pub(crate) fn detached_video_host_resync_reason(
        child_alive: bool,
        child_parent_hwnd: Option<u64>,
        current_host_hwnd: u64,
    ) -> Option<&'static str> {
        if !child_alive {
            Some("child_lost")
        } else if child_parent_hwnd != Some(current_host_hwnd) {
            Some("parent_changed")
        } else {
            None
        }
    }

    #[cfg(windows)]
    fn detached_video_current_host_geometry_settled(&self) -> bool {
        if let Some(window_id) = self.native_video_parked_live_input_window_id {
            // Passive host の HWND を作り直したフレームでは
            // detached_window_hwnd_clear_if_dead がこの latch を false に戻す。保存 placement
            // を新 host へ適用した後のフレームまで presenter rebuild を待つことで、egui の
            // 既定 822x656 host へ一度付け替えるちらつきを避ける。
            self.detached_image_windows
                .iter()
                .find(|window| window.id == window_id)
                .is_some_and(|window| window.initial_placement_applied)
        } else {
            self.detached_viewer_host_geometry_settled
        }
    }

    /// detached host 変更に対する presenter child の再親付けを 1 回試みる。
    /// 戻り値 `true` = 「解決した (再親付け発行 or そもそも不要)」→ 要求フラグを落としてよい。
    /// `false` = 「保留 (mode switch 進行中 / host 未確定などで今は発行できない)」→ フラグを
    /// 残して次フレーム以降に再試行する。旧 host 破棄で presenter が道連れ死する race 窓を
    /// 最小化するため capture 時に即時呼び、取りこぼしを poll で拾う。
    #[cfg(windows)]
    pub(crate) fn try_resync_detached_video_host(&mut self) -> bool {
        if !self.detached_video_presentation_active_or_targeted() {
            return true; // 再親付け対象でない → 要求は破棄してよい
        }
        // Inc 7 (動画→音声モード): presenter は hidden のまま保持され、表示の責務は egui 音楽
        // ビューに移っている。この状態で host resync / SwitchPlacement を走らせると presenter が
        // 再表示され、「video_audio_mode は Some なのに動画が出る」不整合になる。音声モード中の
        // host resync は不要として解決済みにし、正規 exit (Z/Esc/♪) だけが presenter を
        // un-hide / re-place できるようにする。VST ホスト表示中は presenter を意図的に使うため
        // 通常経路へ戻す。
        if self
            .fullscreen_idx
            .is_some_and(|idx| self.video_audio_mode_hides_native_presenter_for(idx))
        {
            return true;
        }
        if self.video_presentation_transition.is_transitioning() {
            return false; // 切替中は重ねられない。完了後に再試行
        }
        // publish HWND は presenter が今実際に出している committed window を指す。ただし
        // child 自体が生きていることだけでは表示先の正しさを保証できない。tray restore では
        // egui host が新 HWND へ作り直された後も child が旧 host の子として生存し、フレームを
        // present し続けながら新 host は黒、という状態になり得る。現在の registry host と
        // GetParent(child) を比較し、child lost と parent mismatch の両方を再同期対象にする。
        let child_hwnd = self
            .fullscreen_idx
            .and_then(|idx| match self.fs_cache.get(&idx) {
                Some(FsCacheEntry::Video { player, .. }) => Some(player.native_presenter_hwnd()),
                _ => None,
            })
            .unwrap_or(0);
        if child_hwnd == 0 {
            return true; // presenter 未確立 → 追従不要
        }
        let current_host_hwnd = self.detached_viewer_host_hwnd_raw();
        if current_host_hwnd == 0 {
            return false; // host registry の再取得待ち。要求を保持して次フレームに再試行。
        }
        let child_alive = crate::video::native_window::is_window_alive(child_hwnd);
        let child_parent_hwnd = child_alive
            .then(|| crate::video::native_window::window_parent(child_hwnd))
            .flatten();
        let Some(reason) = Self::detached_video_host_resync_reason(
            child_alive,
            child_parent_hwnd,
            current_host_hwnd,
        ) else {
            return true; // child は現在の registry host に正しく接続済み。
        };
        if !self.detached_video_current_host_geometry_settled() {
            return false;
        }
        let queued = self.sync_detached_video_child_presenter_rect();
        if queued {
            crate::logger::log(format!(
                "[native-video] detached child host mismatch -> resync presenter \
                 reason={reason} child=0x{child_hwnd:x} child_parent={} \
                 current_host=0x{current_host_hwnd:x} host_generation={}",
                child_parent_hwnd
                    .map(|parent| format!("0x{parent:x}"))
                    .unwrap_or_else(|| "none".to_string()),
                self.detached_viewer_host_generation
            ));
        }
        queued
    }

    /// 毎フレーム、detached child の実親が現在の registry host と一致するか確認し、
    /// child の破棄または親不一致なら現 host へ再親付けして黒表示を復旧する。
    #[cfg(windows)]
    pub(super) fn poll_detached_video_host_resync(&mut self) {
        // detached 動画でなくなったら再親付け要求を掃除する (次 session へ持ち越さない)。
        if !self.detached_video_presentation_active_or_targeted() {
            self.pending_detached_video_host_resync = false;
            return;
        }
        // 「host 変更フラグ待ち」ではなく毎フレーム child の生存と実親を確認する。
        // registration と旧 host teardown の順序に依存せず、遅延した親不一致も拾う。
        if self.try_resync_detached_video_host() {
            self.pending_detached_video_host_resync = false;
        }
    }

    #[cfg(windows)]
    pub(super) fn defer_native_video_source_swap_until_decoder_free(
        &mut self,
        ctx: &egui::Context,
        target_idx: usize,
        autoplay_override: Option<bool>,
        ignore_resume: bool,
        show_preparing_overlay: bool,
        reason: &'static str,
        history_trigger: crate::app::HistoryTrigger,
    ) -> bool {
        let target_path = match self.items.get(target_idx).cloned() {
            Some(GridItem::Video(path)) => path,
            _ => {
                // pending 中に画像などへ移動した場合は、保持していた native presenter を
                // 解放して通常の fullscreen 遷移に任せる。
                self.native_video_source_swap_pending = None;
                return false;
            }
        };
        self.clear_native_video_mouse_seek_holds("source_swap_deferred");
        let now = std::time::Instant::now();
        let parked_live_window_id = self.native_video_parked_live_input_window_id;
        // Inc 7: 音声モードの動画が連続再生 EOF で次動画へ送られた swap かどうか
        // (`handle_video_audio_mode_continuous_eof` が直前に立てる one-shot)。true なら
        // presenter を hidden のまま再利用し、swap 完了後に音声モードを再確立する。
        let keep_audio_mode = self.source_swap_keep_audio_mode;
        let navigation_preview = if reason == "navigation" {
            Some(self.native_video_navigation_preview_for_path(&target_path))
        } else {
            None
        };

        if reason != "tile" {
            self.cancel_stale_video_tile_reopen(Some(target_idx), "deferred-update");
        }
        if self.native_video_source_swap_pending.is_some() {
            if self.fullscreen_idx != Some(target_idx) {
                self.reset_fs_side_panel_runtime_for_file_change();
            }
            self.fullscreen_epub_source = None;
            self.fullscreen_idx = Some(target_idx);
            // Inc 7: 進行中の swap が既に音声モード維持 (audio_mode_after_swap=true) なら、
            // 通常ナビによる update でもその intent を維持する。keep_audio_mode(=この update の
            // 要求) だけで上書きすると、音声モードの swap 完了前に別ナビが入ったとき
            // audio_mode_after_swap が false に潰れ、completion が可視動画を開いて元バグ
            // (黒画面 / 前フレーム固着) に戻る (Codex P1)。通常 swap 同士 (両方 false) は不変。
            let keep_audio_after_update = keep_audio_mode
                || self
                    .native_video_source_swap_pending
                    .as_ref()
                    .is_some_and(|p| p.audio_mode_after_swap);
            // 音声モード維持 swap は fullscreen_idx を target へ進めた瞬間から video_audio_mode も
            // target に合わせる (でないと fs_music_view_active(target) が false になり音楽ビューが
            // 一瞬消える、Codex #5)。
            if keep_audio_after_update {
                self.video_audio_mode = Some(target_idx);
            }
            self.refresh_fullscreen_video_marker_cache(target_idx);
            let pending = self
                .native_video_source_swap_pending
                .as_mut()
                .expect("checked is_some above");
            pending.target_idx = target_idx;
            pending.target_path = target_path;
            pending.autoplay_override = autoplay_override;
            pending.ignore_resume = ignore_resume;
            pending.show_preparing_overlay = show_preparing_overlay;
            pending.reason = reason;
            pending.requested_at = now;
            pending.deadline = now + std::time::Duration::from_secs(10);
            pending.input_seq = self.input_seq;
            pending.history_trigger = history_trigger;
            pending.parked_live_window_id = Self::source_swap_owner_after_update(
                parked_live_window_id,
                pending.parked_live_window_id,
            );
            pending.audio_mode_after_swap = keep_audio_after_update;
            pending
                .native_output
                .set_navigation_preview(navigation_preview);
            crate::logger::log(format!(
                "[native-video] update deferred source swap: reason={reason} target_idx={target_idx} parked_live_window_id={:?}",
                pending.parked_live_window_id
            ));
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "native_video",
                    "source_swap_deferred_update",
                    None,
                    self.input_seq,
                    &[
                        ("target_idx", serde_json::Value::from(target_idx as i64)),
                        ("reason", serde_json::Value::from(reason)),
                    ],
                );
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
            return true;
        }

        let Some(from_idx) = self.fullscreen_idx else {
            return false;
        };
        if from_idx == target_idx {
            return true;
        }
        // Collection navigation can install a newer immutable root in which the playing entry was
        // deleted before it delegates to this established landing. In that case the typed
        // navigation owner keeps the old player under a transient, out-of-range index. The cache
        // entry remains the authoritative source owner, so it is safe to source-swap even though
        // the latest item list no longer has a row at `from_idx`.
        if !matches!(self.items.get(from_idx), Some(GridItem::Video(_)))
            && !matches!(
                self.fs_cache.get(&from_idx),
                Some(FsCacheEntry::Video { .. })
            )
        {
            return false;
        }

        self.save_all_video_resume_positions();
        // Source replacement is a terminal boundary for the strip resource session.  Confirm
        // that this player still owns a presenter before retiring the session, so a failed swap
        // attempt cannot tear down an otherwise reusable same-source strip.  The App thread is
        // the sole owner of `native_output`, so this availability check and the take below are a
        // single ordered transition.  Retiring while the output is still attached also lets
        // `stop_video_seek_strip_session` enqueue SetSeekStrip(None) ahead of any late output.
        let source_output_available =
            self.fs_cache
                .get(&from_idx)
                .is_some_and(|entry| match entry {
                    FsCacheEntry::Video { player, .. } => player.reusable_for_swap(),
                    _ => false,
                });
        if !source_output_available {
            return false;
        }
        let from_path = self
            .fs_cache
            .get(&from_idx)
            .and_then(|entry| match entry {
                FsCacheEntry::Video { player, .. } => Some(player.path().clone()),
                _ => None,
            })
            .expect("validated deferred source output");
        self.stop_video_seek_strip_session(
            crate::video::seek_strip::SeekStripCloseCause::VideoChanged,
        );
        let native_output = match self.fs_cache.get_mut(&from_idx) {
            Some(FsCacheEntry::Video { player, .. }) => {
                player.pause_audio_output();
                player.set_playing_with_origin(false, crate::video::PlaybackStartOrigin::UserPlay);
                player.clear_audio_output_buffer();
                player.take_native_output()
            }
            _ => None,
        };
        let Some(native_output) = native_output else {
            return false;
        };
        native_output.set_navigation_preview(navigation_preview);
        if reason != "tile" {
            self.cancel_stale_video_tile_reopen(Some(from_idx), "deferred-start");
        }

        // 同時 HW decoder 数 1 運用では、旧 decoder の終了を待つ必要がある。
        // ただし NativeVideoOutput はここで App 側に退避し、presenter HWND / DComp
        // tree は生かしたままにする。normal open に落として旧 VideoPlayer ごと落とすと、
        // presenter HWND が消える 150-300ms の穴で背後のアプリや黒画面が見える。
        if from_idx != target_idx {
            self.cleanup_normalize_state_for_fs_idx(from_idx);
            self.fs_cache.remove(&from_idx);
        }
        self.clear_native_video_open_pending("source_swap_defer");
        if self.fullscreen_idx != Some(target_idx) {
            self.reset_fs_side_panel_runtime_for_file_change();
        }
        self.fullscreen_epub_source = None;
        self.fullscreen_idx = Some(target_idx);
        // Inc 7: 音声モード維持 swap は fullscreen_idx を target へ進めた瞬間から
        // video_audio_mode も target に合わせて音楽ビューを継続表示する (Codex #5)。旧 idx の
        // player は上で remove 済み、新 player は completion で insert されるが、
        // draw_fs_music_view は player 不在でも空状態で描けるので穴は空かない。
        if keep_audio_mode {
            self.video_audio_mode = Some(target_idx);
        }
        self.refresh_fullscreen_video_marker_cache(target_idx);
        self.native_video_source_swap_pending = Some(Box::new(NativeVideoSourceSwapPending {
            from_idx,
            from_path,
            target_idx,
            target_path,
            native_output,
            autoplay_override,
            ignore_resume,
            show_preparing_overlay,
            reason,
            requested_at: now,
            deadline: now + std::time::Duration::from_secs(10),
            input_seq: self.input_seq,
            history_trigger,
            cursor_state: self.fullscreen_cursor_state(),
            parked_live_window_id,
            audio_mode_after_swap: keep_audio_mode,
        }));
        crate::logger::log(format!(
            "[native-video] defer source swap: reason={reason} from_idx={from_idx} -> target_idx={target_idx} parked_live_window_id={parked_live_window_id:?}"
        ));
        if crate::perf::is_enabled() {
            crate::perf::event(
                "native_video",
                "source_swap_deferred",
                None,
                self.input_seq,
                &[
                    ("from_idx", serde_json::Value::from(from_idx as i64)),
                    ("target_idx", serde_json::Value::from(target_idx as i64)),
                    ("reason", serde_json::Value::from(reason)),
                ],
            );
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
        true
    }

    /// User media close keeps its established page-list destination. Backspace
    /// and failure cleanup keep using the ordinary page-list/content close APIs.
    #[cfg(windows)]
    pub(super) fn close_fullscreen_to_page_list_for_user(
        &mut self,
    ) -> Option<super::DetachedCloseOwner> {
        if self
            .video_presentation_transition
            .has_pending_terminal_close()
        {
            return None;
        }
        let close_owner = self.projected_detached_close_owner(super::ViewerCloseCause::User);
        if let Some(owner) = close_owner {
            self.begin_detached_close_owner(owner, "media_page_list_user_close");
            self.finish_detached_close_owner(owner, "media_page_list_user_close");
        }
        let deferred = self.video_presentation_transition.is_transitioning();
        self.close_fullscreen_to_page_list();
        if deferred {
            if let Some(owner) = close_owner {
                self.video_presentation_transition
                    .attach_terminal_close_owner(owner);
            }
            None
        } else if self.fullscreen_idx.is_none() {
            close_owner
        } else {
            None
        }
    }

    #[cfg(windows)]
    fn drain_native_video_source_swap_pending_events(
        &mut self,
        ctx: &egui::Context,
    ) -> Option<super::DetachedCloseOwner> {
        // committed 世代は fs_cache ではなく **退避中の native_output** から読む。source
        // swap 中は presenter が pending 側にあり fs_cache の player は native_output を
        // 持たないため、fs_cache 経由だと committed=0 と誤認して旧世代 close を誤受理する
        // (Codex P1)。placement switch 直後に navigation が deferred swap へ入ったケース。
        let Some((fs_idx, committed, parked_live_window_id, events)) = self
            .native_video_source_swap_pending
            .as_ref()
            .map(|pending| {
                (
                    self.fullscreen_idx.unwrap_or(pending.target_idx),
                    pending.native_output.committed_generation(),
                    pending.parked_live_window_id,
                    pending.native_output.drain_events(),
                )
            })
        else {
            return None;
        };
        for envelope in events {
            #[cfg(feature = "test-script")]
            if let Some(dispatch) = envelope.ui_smoke_button_dispatch {
                crate::video::native_ui_smoke::record_button_app_dispatch_rejected(
                    dispatch,
                    "tagged TogglePanorama reached the source-swap pending drain",
                );
            }
            let event = envelope.event;
            match event {
                // window close (× / Alt+F4) も退避中 committed で gate する。通常経路の
                // `handle_native_video_window_event` は fs_cache committed を見るため
                // この drain では使えない。
                crate::video::NativeVideoOutputEvent::Window(
                    crate::video::native_window::NativeVideoWindowEvent::CloseRequested {
                        generation,
                    },
                ) => {
                    if !Self::accept_native_video_close_with_committed(
                        committed,
                        generation,
                        "source_swap_window_close",
                    ) {
                        continue;
                    }
                    if let Some(window_id) = parked_live_window_id {
                        if let Some(pending) = self.native_video_source_swap_pending.take() {
                            pending.native_output.set_navigation_preview(None);
                        }
                        crate::logger::log(format!(
                            "[native-video] parked deferred source swap close ignored: \
                             window_id={window_id} fs_idx={fs_idx} source=window_close"
                        ));
                        return None;
                    }
                    return self.close_fullscreen_to_page_list_for_user();
                }
                crate::video::NativeVideoOutputEvent::Window(event) => {
                    if let Some(owner) = self.handle_native_video_window_event(ctx, fs_idx, event) {
                        return Some(owner);
                    }
                }
                crate::video::NativeVideoOutputEvent::NavigateItem { delta, .. } => {
                    self.navigate_native_video_fullscreen(ctx, fs_idx, delta);
                }
                crate::video::NativeVideoOutputEvent::CloseFullscreen { generation } => {
                    if !Self::accept_native_video_close_with_committed(
                        committed,
                        generation,
                        "source_swap_close",
                    ) {
                        continue;
                    }
                    if let Some(window_id) = parked_live_window_id {
                        if let Some(pending) = self.native_video_source_swap_pending.take() {
                            pending.native_output.set_navigation_preview(None);
                        }
                        crate::logger::log(format!(
                            "[native-video] parked deferred source swap close ignored: \
                             window_id={window_id} fs_idx={fs_idx} source=close_fullscreen"
                        ));
                        return None;
                    }
                    return self.close_fullscreen_to_page_list_for_user();
                }
                crate::video::NativeVideoOutputEvent::PlacementReady {
                    request_id,
                    generation,
                    presenter_hwnd,
                    host_hwnd,
                    requires_retire,
                    ..
                } => {
                    self.video_presentation_transition.dispatch(
                        super::PresentationTransitionEvent::NativeReady {
                            request_id,
                            candidate: super::PresentationCandidate {
                                presenter_hwnd,
                                native_generation: generation,
                                host_hwnd,
                                requires_retire,
                            },
                        },
                    );
                    ctx.request_repaint();
                }
                crate::video::NativeVideoOutputEvent::PlacementCommitted {
                    request_id,
                    generation,
                    ..
                } => {
                    self.video_presentation_transition.dispatch(
                        super::PresentationTransitionEvent::NativeCommitted {
                            request_id,
                            candidate_generation: generation,
                        },
                    );
                    ctx.request_repaint();
                }
                crate::video::NativeVideoOutputEvent::PlacementRetired {
                    request_id,
                    generation,
                } => {
                    self.video_presentation_transition.dispatch(
                        super::PresentationTransitionEvent::NativeRetired {
                            request_id,
                            candidate_generation: generation,
                        },
                    );
                    ctx.request_repaint();
                }
                crate::video::NativeVideoOutputEvent::PlacementAborted { request_id } => {
                    self.video_presentation_transition
                        .dispatch(super::PresentationTransitionEvent::NativeAborted { request_id });
                    ctx.request_repaint();
                }
                crate::video::NativeVideoOutputEvent::PlacementSwitchFailed { request_id } => {
                    self.video_presentation_transition
                        .dispatch(super::PresentationTransitionEvent::NativeFailed { request_id });
                    ctx.request_repaint();
                }
                _ => {}
            }
            if self.native_video_source_swap_pending.is_none() {
                return None;
            }
        }
        None
    }

    #[cfg(windows)]
    pub(super) fn poll_native_video_source_swap_pending(
        &mut self,
        ctx: &egui::Context,
    ) -> Option<super::DetachedCloseOwner> {
        let Some(parked_live_window_id) = self
            .native_video_source_swap_pending
            .as_ref()
            .and_then(|pending| pending.parked_live_window_id)
        else {
            let close_owner = self.drain_native_video_source_swap_pending_events(ctx);
            if !self
                .video_presentation_transition
                .has_pending_terminal_close()
            {
                self.poll_native_video_source_swap_pending_after_owner_gate(ctx);
            }
            return close_owner;
        };

        if !Self::parked_source_swap_poll_owner_matches(
            Some(parked_live_window_id),
            self.native_video_parked_live_input_window_id,
        ) {
            return None;
        }

        let close_owner = self.drain_native_video_source_swap_pending_events(ctx);
        if !self
            .video_presentation_transition
            .has_pending_terminal_close()
        {
            self.poll_native_video_source_swap_pending_after_owner_gate(ctx);
        }
        close_owner
    }

    #[cfg(windows)]
    pub(crate) fn parked_source_swap_poll_owner_matches(
        pending_window_id: Option<u64>,
        current_parked_input_window_id: Option<u64>,
    ) -> bool {
        pending_window_id.is_none() || pending_window_id == current_parked_input_window_id
    }

    /// F12 の入口が、現在 mount 中の context 所有 source-swap を見ているか。
    /// owner=None は mounted/active の共通 stamp なので、active bundle が unmount 中の
    /// root 処理からは所有扱いしない (review-v2.3.0 追補3: 角度B-1)。
    #[cfg(windows)]
    pub(crate) fn current_context_owns_source_swap_pending(&self) -> bool {
        self.native_video_source_swap_pending
            .as_ref()
            .is_some_and(|pending| {
                pending.parked_live_window_id == self.native_video_parked_live_input_window_id
                    && (self.native_video_parked_live_input_window_id.is_some()
                        || !self.other_active_viewer_context_contains_video())
            })
    }

    #[cfg(windows)]
    pub(crate) fn source_swap_owner_after_update(
        current_parked_window_id: Option<u64>,
        _previous_pending_owner: Option<u64>,
    ) -> Option<u64> {
        current_parked_window_id
    }

    #[cfg(windows)]
    pub(crate) fn pending_owner_after_context_transition(
        pending_owner: Option<u64>,
        from_owner: Option<u64>,
        to_owner: Option<u64>,
    ) -> Option<u64> {
        if pending_owner == from_owner {
            to_owner
        } else {
            pending_owner
        }
    }

    /// Window-scoped legacy pending の mounted/active と ParkedLive の ownership 遷移。
    /// Regular-open pending は ViewerContextId を owner に持つため、この window rebinding の
    /// 対象ではない。
    #[cfg(windows)]
    pub(crate) fn rebind_native_video_pending_owners(
        &mut self,
        from_owner: Option<u64>,
        to_owner: Option<u64>,
        _reason: &'static str,
    ) {
        if let Some(pending) = self.native_video_source_swap_pending.as_mut() {
            pending.parked_live_window_id = Self::pending_owner_after_context_transition(
                pending.parked_live_window_id,
                from_owner,
                to_owner,
            );
        }
        if let Some(pending) = self.native_video_fast_swap_pending.as_mut() {
            pending.parked_live_window_id = Self::pending_owner_after_context_transition(
                pending.parked_live_window_id,
                from_owner,
                to_owner,
            );
        }
        if let Some(pending) = self.video_tile_swap_pending.as_mut() {
            pending.parked_live_window_id = Self::pending_owner_after_context_transition(
                pending.parked_live_window_id,
                from_owner,
                to_owner,
            );
        }
        if let Some(pending) = self.media_navigation_pending.as_mut() {
            pending.owner_window_id = Self::pending_owner_after_context_transition(
                pending.owner_window_id,
                from_owner,
                to_owner,
            );
        }
    }

    /// Transfer only the regular-open request whose viewer payload moved to a newly forked
    /// context. Mount, park, and activation do not alter this identity.
    #[cfg(windows)]
    pub(crate) fn transfer_native_video_open_pending_context(
        &mut self,
        from: ViewerContextId,
        to: ViewerContextId,
    ) {
        if let Some(pending) = self.native_video_open_pending.as_mut()
            && pending.owner_context_id == from
        {
            pending.owner_context_id = to;
        }
    }

    #[cfg(windows)]
    pub(crate) fn parked_source_swap_pending_belongs_to_window(
        pending_window_id: Option<u64>,
        window_id: u64,
    ) -> bool {
        pending_window_id == Some(window_id)
    }

    #[cfg(windows)]
    pub(crate) fn discard_parked_source_swap_pending_for_window(
        &mut self,
        window_id: u64,
        reason: &'static str,
    ) -> bool {
        let belongs_to_window =
            self.native_video_source_swap_pending
                .as_ref()
                .is_some_and(|pending| {
                    Self::parked_source_swap_pending_belongs_to_window(
                        pending.parked_live_window_id,
                        window_id,
                    )
                });
        if !belongs_to_window {
            return false;
        }
        if let Some(pending) = self.native_video_source_swap_pending.take() {
            pending.native_output.set_navigation_preview(None);
            crate::logger::log(format!(
                "[native-video] parked deferred source swap discarded: \
                 window_id={window_id} reason={reason} target_idx={} pending_reason={}",
                pending.target_idx, pending.reason
            ));
        }
        true
    }

    /// ParkedLive teardown 時に、その窓が所有する App-global pending だけを破棄する。
    /// (review-v2.3.0 追補2 BA-7: parked pending teardown)
    #[cfg(windows)]
    pub(crate) fn discard_parked_native_video_pending_for_window(
        &mut self,
        window_id: u64,
        reason: &'static str,
    ) -> bool {
        let mut discarded = self.discard_parked_source_swap_pending_for_window(window_id, reason);
        let open_owner = self
            .locate_window_context(window_id)
            .map(|(context_id, _)| context_id);
        if self
            .native_video_open_pending
            .as_ref()
            .is_some_and(|pending| open_owner == Some(pending.owner_context_id))
        {
            self.clear_native_video_open_pending("parked_window_discard");
            discarded = true;
        }
        let discarded_fast = self
            .native_video_fast_swap_pending
            .as_ref()
            .is_some_and(|pending| pending.parked_live_window_id == Some(window_id));
        if discarded_fast {
            self.native_video_fast_swap_pending = None;
            discarded = true;
        }
        let discarded_tile = self
            .video_tile_swap_pending
            .as_ref()
            .is_some_and(|pending| pending.parked_live_window_id == Some(window_id));
        if discarded_tile {
            self.video_tile_swap_pending = None;
            discarded = true;
        }
        if discarded_fast || discarded_tile {
            // fast/tile pending 中の追加ナビは App-global companion に残る。owner pending と
            // 同時に落とさないと別 context の poll が drain する (review-v2.3.0 追補3: A-2)。
            self.native_video_deferred_nav_delta = None;
        }
        discarded
    }

    /// close_fullscreen が現在 mount 中の context に属する pending だけを破棄する。
    #[cfg(windows)]
    pub(crate) fn clear_mounted_native_video_pending(&mut self) {
        let projected = self.projected_viewer_context_id();
        if self
            .native_video_open_pending
            .as_ref()
            .is_some_and(|pending| pending.owner_context_id == projected)
        {
            self.clear_native_video_open_pending("close_fullscreen_mounted");
        }
        // promoted active context は owner=None だが、main close 中は bundle が unmounted。
        // media 窓自身の close は active context を take + mount してからここへ来るため false。
        if self.other_active_viewer_context_contains_video() {
            return;
        }
        if self
            .native_video_source_swap_pending
            .as_ref()
            .is_some_and(|pending| pending.parked_live_window_id.is_none())
            && let Some(pending) = self.native_video_source_swap_pending.take()
        {
            pending.native_output.set_navigation_preview(None);
        }
        if self
            .native_video_fast_swap_pending
            .as_ref()
            .is_some_and(|pending| pending.parked_live_window_id.is_none())
        {
            self.native_video_fast_swap_pending = None;
        }
    }

    #[cfg(windows)]
    fn poll_native_video_source_swap_pending_after_owner_gate(&mut self, ctx: &egui::Context) {
        self.poll_native_video_source_swap_pending_after_owner_gate_with_decoder_count(ctx, || {
            crate::video::decoder::LIVE_VIDEO_DECODE_THREADS
                .load(std::sync::atomic::Ordering::Acquire)
        });
    }

    #[cfg(windows)]
    fn poll_native_video_source_swap_pending_after_owner_gate_with_decoder_count(
        &mut self,
        ctx: &egui::Context,
        live_decoder_count: impl FnOnce() -> usize,
    ) {
        let Some(pending) = self.native_video_source_swap_pending.as_ref() else {
            return;
        };
        let target_idx = pending.target_idx;
        let target_path = pending.target_path.clone();
        let requested_at = pending.requested_at;
        let deadline = pending.deadline;
        let input_seq = pending.input_seq;
        let reason = pending.reason;
        let parked_live_window_id = pending.parked_live_window_id;

        if self.fullscreen_idx != Some(target_idx)
            || !matches!(self.items.get(target_idx), Some(GridItem::Video(path)) if path == &target_path)
        {
            if let Some(pending) = self.native_video_source_swap_pending.take() {
                pending.native_output.set_navigation_preview(None);
            }
            let item_kind = self
                .items
                .get(target_idx)
                .map(Self::grid_item_kind_for_source_swap_log)
                .unwrap_or("missing");
            crate::logger::log(format!(
                "[native-video] deferred source swap dropped: reason=context_mismatch \
                 current_fs_idx={:?} target_idx={target_idx} target_item_kind={item_kind} \
                 parked_live_window_id={parked_live_window_id:?}",
                self.fullscreen_idx
            ));
            return;
        }

        if !pending.native_output.reusable_for_swap() {
            if let Some(pending) = self.native_video_source_swap_pending.take() {
                pending.native_output.set_navigation_preview(None);
            }
            crate::logger::log(format!(
                "[native-video] deferred source swap aborted: presenter closed target_idx={target_idx}"
            ));
            self.show_feedback_warning("動画プレゼンターが閉じられました".to_string());
            if let Some(window_id) = parked_live_window_id {
                crate::logger::log(format!(
                    "[native-video] parked deferred source swap aborted; closing owner after poll: \
                     window_id={window_id} target_idx={target_idx} reason=presenter_closed"
                ));
                // mount 中 bundle を先に snapshot へ戻し、共通 teardown seam で owner 窓だけ閉じる。
                // close_fullscreen は mounted main を誤って閉じるため呼ばない。
                // (review-v2.3.0 追補7: R1 第2波 P2-1)
                self.request_parked_live_media_close_after_poll(
                    window_id,
                    "source_swap_presenter_closed",
                );
                ctx.request_repaint();
                return;
            }
            self.close_fullscreen();
            return;
        }

        if reason == "navigation" {
            let debounce = std::time::Duration::from_millis(NATIVE_VIDEO_NAV_SWAP_DEBOUNCE_MS);
            let elapsed = requested_at.elapsed();
            if elapsed < debounce {
                ctx.request_repaint_after(debounce - elapsed);
                return;
            }
        }

        let max_live_video_decode_threads = crate::video::decoder::MAX_LIVE_VIDEO_DECODE_THREADS;
        let live_decoders = live_decoder_count();
        if live_decoders >= max_live_video_decode_threads {
            let now = std::time::Instant::now();
            if now >= deadline {
                if let Some(pending) = self.native_video_source_swap_pending.take() {
                    pending.native_output.set_navigation_preview(None);
                }
                crate::logger::log(format!(
                    "[native-video] deferred source swap timeout: reason={reason} target_idx={target_idx} waited_ms={:.1} live_video_decode_threads={live_decoders}",
                    requested_at.elapsed().as_secs_f64() * 1000.0
                ));
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "native_video",
                        "source_swap_deferred_timeout",
                        None,
                        input_seq,
                        &[
                            ("target_idx", serde_json::Value::from(target_idx as i64)),
                            (
                                "wait_ms",
                                serde_json::Value::from(
                                    requested_at.elapsed().as_secs_f64() * 1000.0,
                                ),
                            ),
                            (
                                "live_video_decode_threads",
                                serde_json::Value::from(live_decoders as i64),
                            ),
                            ("reason", serde_json::Value::from(reason)),
                        ],
                    );
                }
                self.show_feedback_error(
                    "前の動画デコード終了待ちがタイムアウトしました".to_string(),
                );
                if let Some(window_id) = parked_live_window_id {
                    crate::logger::log(format!(
                        "[native-video] parked deferred source swap timed out; closing owner after poll: \
                         window_id={window_id} target_idx={target_idx} reason={reason}"
                    ));
                    // (review-v2.3.0 追補7: R1 第2波 P2-1)
                    self.request_parked_live_media_close_after_poll(
                        window_id,
                        "source_swap_decoder_timeout",
                    );
                    ctx.request_repaint();
                    return;
                }
                self.close_fullscreen();
            } else {
                ctx.request_repaint_after(
                    deadline
                        .saturating_duration_since(now)
                        .min(std::time::Duration::from_millis(50)),
                );
            }
            return;
        }

        let pending = match self.native_video_source_swap_pending.take() {
            Some(pending) => pending,
            None => return,
        };
        let NativeVideoSourceSwapPending {
            from_idx,
            target_idx,
            target_path,
            native_output,
            autoplay_override,
            ignore_resume,
            show_preparing_overlay,
            reason,
            requested_at,
            input_seq,
            history_trigger,
            cursor_state,
            parked_live_window_id,
            audio_mode_after_swap,
            ..
        } = *pending;

        let source_epoch = self.next_native_video_source_epoch();
        let started_at = std::time::Instant::now();
        self.activity_gate.bump();
        let mut new_player = self.build_video_player_for_open(
            target_idx,
            target_path.clone(),
            false,
            autoplay_override,
            ignore_resume,
            crate::video::VideoOutputConsumer::Presentation,
            None,
        );
        // 音声モードを維持する source swap は、decoder event を engine が取り込む前に
        // audio-only ファイルと同じ readiness 要件へ切り替える。presenter は引き続き
        // hidden consume-and-hold だが、再生開始は FirstFrameReady に依存しない。
        if audio_mode_after_swap {
            new_player.set_media_visual_mode(music_core::MediaVisualMode::Music);
        }
        if matches!(history_trigger, crate::app::HistoryTrigger::AutoAdvance) {
            new_player
                .register_playback_start(crate::video::PlaybackStartOrigin::ContinuousAdvance);
        }
        new_player.attach_native_output(native_output);
        let payload = new_player.build_switch_source_payload(
            source_epoch,
            show_preparing_overlay,
            self.video_user_rotation_for_path(&target_path),
        );
        new_player.switch_native_source(payload);

        self.fs_cache.insert(
            target_idx,
            FsCacheEntry::Video {
                player: Box::new(new_player),
                load_seq: self.input_seq,
            },
        );
        self.init_normalize_state_for_opened_video(target_idx);
        let completed_via_open_fullscreen = self
            .complete_native_video_deferred_source_swap_viewer_state(
                ctx,
                target_idx,
                cursor_state,
                parked_live_window_id,
                history_trigger,
            );
        self.maybe_start_normalize_scan_for_play_intent(target_idx);

        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&target_idx) {
            crate::logger::log(format!(
                "[video-debug] post-deferred-swap state: idx={target_idx} engine_state={} seek_serial={} clock_is_playing={} pos={:.3} video_rx_len={} audio_rx_len={} pending_frames={}",
                player.engine_state_name(),
                player.current_seek_serial(),
                player.is_playing(),
                player.position(),
                player.video_rx_len(),
                player.audio_rx_len(),
                player.pending_frames()
            ));
        }

        if show_preparing_overlay {
            self.set_native_video_tile_preparing_overlay(target_idx);
        } else if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&target_idx) {
            player.set_native_tile_overlay(None);
        }
        self.sync_native_video_metadata(target_idx);
        self.sync_native_video_timeline_markers(target_idx);
        self.sync_native_video_vst3_available(target_idx);
        self.sync_native_video_vst3_panel(target_idx);

        // Inc 7 (音声モード連続再生 EOF): この swap は音声モードの動画から次動画への送りだった
        // ので、動画セットアップ (上の sync 群) を終えた直後に「動画→音声モード」を再確立する。
        // 再利用した presenter は既に hidden なので、`enter_video_audio_mode` は VST/owner/HUD の
        // 後始末 + entry_target 捕捉 + video_audio_mode=Some(target) + music_bookmarks 再ロード
        // フラグを行い、set_native_window_visible(false) は既 hidden への冪等 no-op になる。
        // 通常 completion では `open_fullscreen(target_idx)` が video_audio_mode を一旦 None に
        // した後この 1 箇所で戻す。ParkedLive completion は `open_fullscreen` を呼ばず、
        // defer 開始時に video_audio_mode=Some(target) へ進めた bundle 内状態をそのまま保つ。
        if audio_mode_after_swap {
            if completed_via_open_fullscreen {
                self.enter_video_audio_mode(
                    ctx,
                    target_idx,
                    VideoAudioEnterSource::DeferredCompletion,
                );
            } else {
                // ParkedLive completion does not call open_fullscreen, so rebuild the native
                // resource owner explicitly from the new source epoch. Never carry the old
                // source/HWND join across SwitchSource.
                let entry_target = self
                    .native_video_target_for_presentation(self.viewer_presentation)
                    .map(super::VideoAudioPhysicalTarget::from_tuple);
                self.video_audio_mode = Some(target_idx);
                self.arm_video_audio_presenter_retirement(ctx, target_idx, entry_target);
            }
        }

        if reason == "tile" {
            if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&target_idx) {
                player.set_playing_with_origin(false, crate::video::PlaybackStartOrigin::UserPlay);
            }
            self.video_tile_mode_active = true;
            self.video_tile_swap_pending = Some(VideoTileSwapPending {
                target_idx,
                target_path: target_path.clone(),
                source_epoch,
                started_at,
                deadline: started_at + std::time::Duration::from_secs(2),
                parked_live_window_id,
            });
            self.video_tile_reopen_pending = false;
            self.video_tile_reopen_deadline = None;
        } else {
            self.native_video_fast_swap_pending = Some(NativeVideoFastSwapPending {
                target_idx,
                target_path: target_path.clone(),
                source_epoch,
                started_at,
                deadline: started_at + std::time::Duration::from_secs(2),
                parked_live_window_id,
            });
        }

        crate::logger::log(format!(
            "[native-video] deferred source swap queued: reason={reason} from={from_idx} to={target_idx} epoch={source_epoch} waited_ms={:.1}",
            requested_at.elapsed().as_secs_f64() * 1000.0
        ));
        if crate::perf::is_enabled() {
            crate::perf::event(
                "native_video",
                "source_swap_deferred_start",
                None,
                input_seq,
                &[
                    ("from_idx", serde_json::Value::from(from_idx as i64)),
                    ("target_idx", serde_json::Value::from(target_idx as i64)),
                    ("source_epoch", serde_json::Value::from(source_epoch as i64)),
                    (
                        "wait_ms",
                        serde_json::Value::from(requested_at.elapsed().as_secs_f64() * 1000.0),
                    ),
                    ("reason", serde_json::Value::from(reason)),
                ],
            );
        }
        ctx.request_repaint();
    }

    #[cfg(windows)]
    fn grid_item_kind_for_source_swap_log(item: &GridItem) -> &'static str {
        match item {
            GridItem::Folder { .. } => "folder",
            GridItem::Image(_) => "image",
            GridItem::Video(_) => "video",
            GridItem::Audio(_) => "audio",
            GridItem::ZipFile(_) => "zip-file",
            GridItem::PdfFile(_) => "pdf-file",
            GridItem::ConvertibleArchive { .. } => "convertible-archive",
            GridItem::ZipImage { .. } => "zip-image",
            GridItem::ZipDir { .. } => "zip-dir",
            GridItem::PdfPage { .. } => "pdf-page",
            GridItem::Stack { .. } => "stack",
            GridItem::SearchContainer { .. } => "search-container",
            GridItem::CollectionPlaceholder { .. } => "collection-placeholder",
        }
    }

    #[cfg(windows)]
    pub(crate) fn complete_native_video_deferred_source_swap_viewer_state(
        &mut self,
        ctx: &egui::Context,
        target_idx: usize,
        cursor_state: crate::ui_fullscreen::FullscreenCursorState,
        parked_live_window_id: Option<u64>,
        history_trigger: crate::app::HistoryTrigger,
    ) -> bool {
        if let Some(window_id) = parked_live_window_id {
            self.video_continuous_last_eof = None;
            self.refresh_fullscreen_video_marker_cache(target_idx);
            self.record_reading_history(target_idx, history_trigger);
            crate::logger::log(format!(
                "[native-video] parked deferred source swap committed without open_fullscreen: \
                 window_id={window_id} target_idx={target_idx}"
            ));
            ctx.request_repaint();
            return false;
        }

        // deferred swap を確定する open_fullscreen は「viewer 内ナビ」相当なので、
        // open_fullscreen 冒頭の一括ガードが現在の `viewer_presentation` から presentation
        // 維持 one-shot を焼き付ける。pending 中の F12 は player 不在で設定だけ反転しないよう
        // 共通入口で無視する (review-v2.3.0 追補3: 角度B-1、案a)。
        self.open_fullscreen(target_idx, history_trigger);
        self.restore_fullscreen_cursor_state(ctx, cursor_state);
        true
    }

    #[cfg(windows)]
    pub(super) fn ensure_native_video_front(&mut self) {
        if self.fullscreen_idx.is_none() {
            self.sync_native_video_main_cloak(false);
            if self.native_video_front_synced_hwnd != 0 {
                // CP7: フルスクリーン解除時に DspBridge 側の owner / hud HWND 登録もクリア。
                self.dsp_bridge.unregister_fullscreen_owner();
                self.dsp_bridge.set_hud_hwnd(0);
                self.vst_geometry_tracker.clear();
            }
            self.native_video_front_synced_hwnd = 0;
            self.native_video_front_last_raise = None;
            self.native_video_front_recover_after_external_foreground = false;
            return;
        }
        // Inc 7 hidden presenter (動画→音声モード): presenter は生存しているが hide されて
        // いる (egui 音楽ビュー表示中)。presenter HWND は非 0 のままなので、明示的に
        // 「非アクティブ」扱いにして owner / HUD 登録を外す (現行 detach 方式で hwnd=0
        // だったときと同じ挙動)。exit で video_audio_mode=None に戻ると次フレームの
        // 通常経路が presenter HWND を再登録する。cloak は update ループ側の
        // `native_video_fullscreen_active_for_main_backdrop`(!fs_music_view_active) が
        // 制御するのでここでは触らない (hwnd==0 分岐と同じ)。
        //
        // 7e: VST ホスト表示中 (`video_audio_vst` Some) は presenter を un-hide して VST owner に
        // するので、この early-return を通さず下の通常 owner 登録経路へ落とす。
        if self.video_audio_mode.is_some() && self.video_audio_vst.is_none() {
            if self.native_video_front_synced_hwnd != 0 {
                self.dsp_bridge.unregister_fullscreen_owner();
                self.dsp_bridge.set_hud_hwnd(0);
                self.vst_geometry_tracker.clear();
            }
            self.native_video_front_synced_hwnd = 0;
            self.native_video_front_last_raise = None;
            self.native_video_front_recover_after_external_foreground = false;
            return;
        }
        // Presentation reducer が permit を閉じている間は presenter/HUD/VST の recovery を
        // 独自に走らせない。candidate publish と outgoing retire を同じ owner が完結した後に
        // 次フレームで再同期する。
        if !self
            .video_presentation_transition
            .z_order_recovery_permitted()
        {
            return;
        }
        let (hwnd, hud_hwnd) = self
            .fullscreen_idx
            .and_then(|idx| {
                self.pending_native_video_output_hwnds_for_fs(idx)
                    .or_else(|| {
                        self.fs_cache.get(&idx).and_then(|entry| match entry {
                            FsCacheEntry::Video { player, .. } => {
                                let hwnd = player.native_presenter_hwnd();
                                if hwnd == 0 {
                                    None
                                } else {
                                    Some((hwnd, player.native_hud_hwnd()))
                                }
                            }
                            _ => None,
                        })
                    })
            })
            .unwrap_or((0, 0));
        if hwnd == 0 {
            if self.native_video_front_synced_hwnd != 0 {
                self.dsp_bridge.unregister_fullscreen_owner();
                self.dsp_bridge.set_hud_hwnd(0);
                self.vst_geometry_tracker.clear();
            }
            self.native_video_front_synced_hwnd = 0;
            self.native_video_front_last_raise = None;
            self.native_video_front_recover_after_external_foreground = false;
            return;
        }
        let is_new_hwnd = hwnd != self.native_video_front_synced_hwnd;
        let fullscreen_presentation =
            matches!(self.viewer_presentation, ViewerPresentation::Fullscreen);
        if !is_new_hwnd {
            // 既存 HWND が継続しているケースでも、HUD HWND は遅延生成されることがあるので
            // bridge 側の登録値が古い (0) のままにならないよう毎フレーム refresh する。
            self.sync_native_video_main_cloak(false);
            // foreground 復旧 / VST owner / HUD topmost 保守は fullscreen 専用。
            // in-window / detached viewer では presenter は通常ウィンドウの child なので、
            // メイン HWND が foreground であることが正常。ここで presenter を raise すると
            // F12 別ウィンドウがメイン操作を奪い返してしまう。
            if !fullscreen_presentation {
                self.dsp_bridge.unregister_fullscreen_owner();
                self.dsp_bridge.set_hud_hwnd(0);
                self.vst_geometry_tracker.clear();
                self.native_video_front_last_raise = None;
                self.native_video_front_recover_after_external_foreground = false;
                return;
            }
            self.dsp_bridge.set_hud_hwnd(hud_hwnd);
            // PrintScreen / Snipping Tool の範囲選択後や native startup の競合で
            // egui 側の黒 backdrop が presenter HWND より前に残ることがある。
            // UI thread から presenter HWND を直接 SetWindowPos せず、復旧が必要な
            // foreground 状態を観測したら presenter 所有スレッドへ依頼する。
            let now = std::time::Instant::now();
            let foreground_hwnd = foreground_observer::foreground_hwnd();
            let editor_snapshot = self.dsp_bridge.editor_ui_snapshot();
            let editors = crate::video::dsp::read_editor_ui_snapshot(&editor_snapshot);
            let foreground_group = crate::video::native_window::ui_group_for_hwnd(
                foreground_hwnd,
                &editors.hwnd_pids,
                &editors.bridge_pids,
            );
            let foreground_is_presenter =
                foreground_hwnd == hwnd || (hud_hwnd != 0 && foreground_hwnd == hud_hwnd);
            let internal_foreground_needs_recover = foreground_group
                == crate::video::native_window::ForegroundUiGroup::OwnProcess
                && !foreground_is_presenter;
            match foreground_group {
                crate::video::native_window::ForegroundUiGroup::External => {
                    self.native_video_front_recover_after_external_foreground = true;
                }
                crate::video::native_window::ForegroundUiGroup::OwnProcess
                    if internal_foreground_needs_recover =>
                {
                    self.native_video_front_recover_after_external_foreground = true;
                }
                // An editor is owned by this presentation, so it neither arms
                // recovery nor triggers a raise while its controls have focus.
                _ => {}
            }
            let presenter_raise_due = self
                .native_video_front_last_raise
                .map(|last| now.duration_since(last) >= std::time::Duration::from_millis(250))
                .unwrap_or(true);
            if presenter_raise_due
                && foreground_group == crate::video::native_window::ForegroundUiGroup::OwnProcess
                && self.native_video_front_recover_after_external_foreground
            {
                let recover_reason = if internal_foreground_needs_recover {
                    "internal-foreground"
                } else {
                    "external-return"
                };
                let mut requested = false;
                if let Some(pending) = self.native_video_source_swap_pending.as_ref() {
                    if pending.native_output.hwnd() == hwnd {
                        pending.native_output.request_presenter_raise();
                        requested = true;
                    }
                } else if let Some(idx) = self.fullscreen_idx {
                    if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&idx) {
                        if player.native_presenter_hwnd() == hwnd {
                            player.request_presenter_raise();
                            requested = true;
                        }
                    }
                }
                if requested {
                    crate::logger::log(format!(
                        "[native-video] request presenter recover reason={} hwnd=0x{:x} foreground=0x{:x} hud=0x{:x}",
                        recover_reason, hwnd, foreground_hwnd, hud_hwnd
                    ));
                    self.native_video_front_last_raise = Some(now);
                    self.native_video_front_recover_after_external_foreground = false;
                }
            }
            // 実機修正 (2026-05-12 C): VST window が top/bottom bar 帯に重なっていたら
            // ドラッグ/リサイズ終了後に自動で押し出す。`SWP_ASYNCWINDOWPOS` で非同期
            // 送信なので bridge GUI スレッドをブロックしない (= 旧 clamp の crash 回避)。
            self.tick_vst_window_overlap_adjustment(hwnd);
            return;
        }

        // The native HWND is created and raised on the presenter thread. Calling
        // SetWindowPos on that HWND from the egui UI thread can synchronously
        // cross into the presenter thread / DWM while HUD seek and overlay input
        // are active, which has produced UI-thread hangs. Owner z-order plus the
        // fullscreen black backdrop now cover the startup race, so the UI thread
        // only records the new HWND and leaves z-order mutation to its owner
        // thread.
        self.native_video_front_synced_hwnd = hwnd;
        self.native_video_front_last_raise = Some(std::time::Instant::now());
        self.native_video_front_recover_after_external_foreground = false;

        // CP7: presenter HWND が確定したので、DspBridge に owner / HUD HWND を登録する。
        // - `register_fullscreen_owner(presenter_hwnd)`: VST editor の owner を presenter HWND に
        //   強制 (= `current_gui_owner_hwnd` がフルスクリーン中は presenter を最優先で返す)。
        // - `set_hud_hwnd(hud_hwnd)`: HUD HWND を「raise allowlist の mIV 既知 HWND」として登録
        //   (= `foreground_allows_hud_raise` で許可される)。**owner 候補には絶対に出さない**
        //   (= `current_gui_owner_hwnd` 内で除外済み)。
        // in-window / detached viewer では VST editor の owner を presenter にしない
        // (WS_CHILD を owner にすると z-order/focus が壊れる。Codex P3)。
        if fullscreen_presentation {
            self.dsp_bridge.register_fullscreen_owner(hwnd);
            self.dsp_bridge.set_hud_hwnd(hud_hwnd);
        } else {
            self.dsp_bridge.unregister_fullscreen_owner();
            self.dsp_bridge.set_hud_hwnd(0);
            self.vst_geometry_tracker.clear();
        }
        self.sync_native_video_main_cloak(false);
        // 実機修正 (2026-05-12 P1 致命的問題): cross-process SetWindowPos(VST_HWND) は
        // bridge GUI スレッドをブロックして bridge 自殺 → VST 全消失。clamp 機能完全削除。
        crate::video::native_window::log_state(hwnd, "synced");
        crate::logger::log(format!(
            "[native-video] synced fullscreen presenter hwnd=0x{hwnd:x}"
        ));
    }

    /// 実機修正 (2026-05-12 C, Codex P1 #2/#3/#4 反映): VST GUI window が HUD top/bottom bar 帯と
    /// 重なる位置に **drag/resize で動かした後**、rect が 250ms 安定したら自動で外へ押し出す。
    ///
    /// ## 安全策まとめ
    ///   1. **rect 安定検出 (250ms)**: drag/resize 終了を `GetWindowRect` 比較で検出。
    ///   2. **1 イベント 1 発火**: 安定検出後 `SetWindowPos` を 1 回だけ呼んで pending を clear。
    ///   3. **`SWP_ASYNCWINDOWPOS`**: 非同期送信で bridge GUI スレッドをブロックしない。
    ///   4. **HWND 正規化** (Codex P1 #4): `GetAncestor(hwnd, GA_ROOT)` で top-level に揃え、
    ///      `WS_CHILD` style の child HWND は skip。stale / child 混入リスクを排除。
    ///   5. **マルチモニター安全** (Codex P1 #3): VST のタイトルバー中央点が presenter rect 内に
    ///      ない場合は nudge しない (= 上配置の別ディスプレイへ移動した VST を引き戻さない)。
    ///   6. **タイトルバー検出のみ** (Codex P1 #2): bottom 側は「VST 全体の bottom」ではなく
    ///      「VST のタイトルバー上端 (= rect.top + ~30px) が seek bar 帯と重なる」場合のみ発火。
    ///      大きい VST を画面下半分に置いただけで window 全体が動く症状を防ぐ。
    #[cfg(windows)]
    fn tick_vst_window_overlap_adjustment(&mut self, presenter_hwnd: u64) {
        use std::time::{Duration, Instant};
        use windows::Win32::Foundation::HWND as Win32Hwnd;
        use windows::Win32::Foundation::RECT as Win32Rect;
        use windows::Win32::UI::HiDpi::GetDpiForWindow;
        use windows::Win32::UI::WindowsAndMessaging::{
            GA_ROOT, GWL_STYLE, GetAncestor, GetWindowLongPtrW, GetWindowRect, IsWindow,
            IsWindowVisible, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
            WS_CHILD,
        };
        let editor_arc = self.dsp_bridge.editor_ui_snapshot();
        let editors = crate::video::dsp::read_editor_ui_snapshot(&editor_arc);
        let raw_list: Vec<u64> = editors.hwnds.iter().copied().collect();

        // HWND 正規化 (Codex 続編 P2 反映): 順序を「先に GA_ROOT で正規化 → 正規化後の root に
        // 対して IsWindow / IsWindowVisible / WS_CHILD を検査」に修正。
        // 旧版は raw HWND が WS_CHILD なら即 skip していたが、これだと「子 HWND の root を辿って
        // 正規化する」目的が満たせない (= child が混じった場合に正規化路に入る前に弾かれていた)。
        // GA_ROOT は raw が既に top-level なら同じ HWND を返すので、常に正規化を先に行うのが安全。
        let mut normalized: std::collections::HashSet<u64> = std::collections::HashSet::new();
        for raw in raw_list.iter().copied() {
            let h = Win32Hwnd(raw as *mut _);
            if !unsafe { IsWindow(Some(h)) }.as_bool() {
                continue;
            }
            // (1) 先に GA_ROOT で top-level に正規化。
            let root = unsafe { GetAncestor(h, GA_ROOT) };
            if root.0.is_null() {
                continue;
            }
            // (2) 正規化後の root に対して生存/可視/style を検査。
            if !unsafe { IsWindow(Some(root)) }.as_bool() {
                continue;
            }
            if !unsafe { IsWindowVisible(root) }.as_bool() {
                continue;
            }
            let root_style = unsafe { GetWindowLongPtrW(root, GWL_STYLE) } as u32;
            if (root_style & WS_CHILD.0) != 0 {
                // GA_ROOT が child を返すのは異常ケース (top-level でない) なので skip。
                continue;
            }
            normalized.insert(root.0 as u64);
        }

        if normalized.is_empty() {
            self.vst_geometry_tracker.clear();
            return;
        }
        // editor 一覧に居なくなった HWND は tracker からも削除 (= stale 防止)。
        self.vst_geometry_tracker
            .retain(|k, _| normalized.contains(k));

        let presenter_win = Win32Hwnd(presenter_hwnd as *mut _);
        let mut presenter_rect = Win32Rect::default();
        if unsafe { GetWindowRect(presenter_win, &mut presenter_rect) }.is_err() {
            return;
        }
        let dpi = unsafe { GetDpiForWindow(presenter_win) } as f32;
        let os_ppp = (dpi / 96.0).max(0.5);
        let overlay_ppp = crate::video::native_presenter::effective_overlay_pixels_per_point(
            os_ppp,
            self.settings.ui_scale_factor,
        );
        let top_band_px = (62.0_f32 * overlay_ppp).round() as i32; // 54pt + 8pt margin
        let thumbnail_strip_visible = !self.video_tile_mode_active
            && matches!(
                self.video_seek_strip_view().mode(),
                Some(crate::settings::VideoSeekStripMode::Thumbnails)
            );
        let normal_seek_bar_visible = self
            .settings
            .video_seek_bar_with_strip
            .is_visible(thumbnail_strip_visible);
        let bottom_bar_height = crate::video::native_presenter::resolved_video_bottom_bar_height(
            normal_seek_bar_visible,
        );
        let bottom_margin = if bottom_bar_height > 0.0 { 8.0 } else { 0.0 };
        let bottom_band_px = ((bottom_bar_height + bottom_margin) * overlay_ppp).round() as i32;
        // VST editor は bridge 所有の別 HWND なのでアプリ内 UI 倍率を掛けない。
        let titlebar_px = (30.0_f32 * os_ppp).round() as i32;
        let presenter_top = presenter_rect.top;
        let presenter_bottom = presenter_rect.bottom;
        let zone_top_limit = presenter_top + top_band_px;
        let zone_bottom_limit = presenter_bottom - bottom_band_px;

        let now = Instant::now();
        let debug = crate::video::native_presenter::hud_debug_enabled();
        let detached_debug = Self::detached_image_window_debug_enabled();

        for raw in normalized {
            let hwnd = Win32Hwnd(raw as *mut _);
            let mut rect = Win32Rect::default();
            if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err() {
                continue;
            }
            // 実機修正 (Codex 続編 P2 反映): 初回観測時は **pending=false** で挿入する。
            // 旧版は or_insert_with で pending=true → 既に開いていた VST が overlapping
            // 位置にあるだけで 250ms 後に勝手に動く症状になった。「drag/resize 後のみ動かす」
            // 仕様にするには、初回観測 → 何もしない / その後 rect_changed が起きたら pending=true
            // で 250ms 安定後に発火、という形にする。
            let entry = self
                .vst_geometry_tracker
                .entry(raw)
                .or_insert_with(|| (rect, now, false));
            let rect_changed = entry.0.left != rect.left
                || entry.0.top != rect.top
                || entry.0.right != rect.right
                || entry.0.bottom != rect.bottom;
            if rect_changed {
                entry.0 = rect;
                entry.1 = now;
                entry.2 = true;
                continue;
            }
            if !entry.2 {
                continue;
            }
            if now.duration_since(entry.1) < Duration::from_millis(250) {
                continue;
            }
            entry.2 = false;

            // マルチモニター安全 (Codex P1 #3): VST のタイトルバー中央点が presenter rect の内側に
            // あるときだけ nudge する。上/横に別モニターで VST を動かした場合は nudge せず放置。
            let titlebar_center_x = (rect.left + rect.right) / 2;
            let titlebar_center_y = rect.top + titlebar_px / 2;
            let inside_presenter = titlebar_center_x >= presenter_rect.left
                && titlebar_center_x < presenter_rect.right
                && titlebar_center_y >= presenter_rect.top
                && titlebar_center_y < presenter_rect.bottom;
            if !inside_presenter {
                if debug {
                    crate::logger::log(format!(
                        "[HUD-DEBUG] vst overlap skip (off-monitor): hwnd=0x{raw:x} rect.top={} \
                         titlebar_center=({},{}) presenter=({},{} {}x{})",
                        rect.top,
                        titlebar_center_x,
                        titlebar_center_y,
                        presenter_rect.left,
                        presenter_rect.top,
                        presenter_rect.right - presenter_rect.left,
                        presenter_rect.bottom - presenter_rect.top,
                    ));
                }
                continue;
            }

            // タイトルバー重なり判定 (Codex P1 #2):
            //   - top 帯: タイトルバー上端 (= rect.top) が top 帯内 → 押し下げ
            //   - bottom 帯: タイトルバー帯 (rect.top..rect.top+titlebar_px) が bottom 帯と交差 → 押し上げ
            let titlebar_top = rect.top;
            let titlebar_bot = rect.top + titlebar_px;
            let overlaps_top_band = titlebar_top < zone_top_limit;
            let overlaps_bottom_band =
                titlebar_bot > zone_bottom_limit && titlebar_top < presenter_bottom;
            let target_top = if overlaps_top_band {
                Some(zone_top_limit)
            } else if overlaps_bottom_band {
                // タイトルバーを seek bar の上に出す: titlebar_bot == zone_bottom_limit になる位置
                Some(zone_bottom_limit - titlebar_px)
            } else {
                None
            };
            if let Some(t) = target_top {
                if t != rect.top {
                    if detached_debug {
                        self.log_detached_viewport_placement_event(
                            "vst_overlap_clamp",
                            "native_set_window_pos",
                            format!(
                                "hwnd=0x{raw:x} old=({},{} {}x{}) new_top={t} \
                                 overlaps_top={overlaps_top_band} overlaps_bottom={overlaps_bottom_band}",
                                rect.left,
                                rect.top,
                                rect.right - rect.left,
                                rect.bottom - rect.top
                            ),
                        );
                    }
                    let ok = unsafe {
                        crate::presentation_observer::set_window_pos(
                            hwnd,
                            None,
                            rect.left,
                            t,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
                            crate::presentation_observer::WindowRole::Other,
                            "app::clamp_vst_windows_away_from_video_ui",
                        )
                    }
                    .is_ok();
                    if debug {
                        crate::logger::log(format!(
                            "[HUD-DEBUG] vst overlap nudge: hwnd=0x{raw:x} old_top={} new_top={t} \
                             overlaps_top={overlaps_top_band} overlaps_bottom={overlaps_bottom_band} ok={ok}",
                            rect.top
                        ));
                    }
                }
            }
        }
    }

    #[cfg(windows)]
    pub(super) fn native_video_input_owner_blocks_main_focus(&self) -> bool {
        // 音声モードへ入った直後は HWND がまだ可視でも、入力 owner は native presenter から
        // egui music viewport へ移行中である。可視 HWND の有無ではなく、exact owner を持つ
        // typed handoff が未完了かどうかで main-focus close を抑止する。hide が pump で commit
        // した SettledHidden 以降は music viewport が owner なので false。
        if self.video_audio_mode.is_some() && self.video_audio_vst.is_none() {
            return self
                .video_audio_mode_runtime
                .as_ref()
                .is_some_and(|runtime| {
                    runtime.fs_idx == self.video_audio_mode.unwrap()
                        && self.video_audio_presenter_owner_matches(runtime.presenter_owner)
                        && matches!(
                            runtime.presenter_phase,
                            super::VideoAudioPresenterPhase::ViewportHandoff { .. }
                        )
                        && self.viewer_presentation == ViewerPresentation::Fullscreen
                });
        }
        self.fullscreen_idx.is_some_and(|idx| {
            self.pending_native_video_output_active_for_fs(idx)
                || self.fs_cache.get(&idx).is_some_and(|entry| match entry {
                    FsCacheEntry::Video { player, .. } => {
                        player.native_presenter_hwnd() != 0 || player.native_presenter_pending()
                    }
                    _ => false,
                })
        })
    }

    #[cfg(windows)]
    fn video_audio_presenter_owner_for(
        &self,
        fs_idx: usize,
    ) -> Option<super::VideoAudioPresenterOwner> {
        let player = match self.fs_cache.get(&fs_idx)? {
            FsCacheEntry::Video { player, .. } => player,
            _ => return None,
        };
        let presenter_hwnd = player.native_presenter_hwnd();
        if presenter_hwnd == 0 {
            return None;
        }
        Some(super::VideoAudioPresenterOwner {
            context_id: self.projected_viewer_context_id(),
            fs_idx,
            source_epoch: player.native_source_epoch()?,
            presenter_hwnd,
            committed_generation_floor: player.native_committed_generation()?,
        })
    }

    #[cfg(windows)]
    fn video_audio_presenter_owner_matches(&self, owner: super::VideoAudioPresenterOwner) -> bool {
        self.projected_viewer_context_id() == owner.context_id
            && self.fullscreen_idx == Some(owner.fs_idx)
            && self
                .fs_cache
                .get(&owner.fs_idx)
                .is_some_and(|entry| match entry {
                    FsCacheEntry::Video { player, .. } => {
                        player.native_presenter_hwnd() == owner.presenter_hwnd
                            && player.native_source_epoch() == Some(owner.source_epoch)
                            && player.native_committed_generation()
                                == Some(owner.committed_generation_floor)
                    }
                    _ => false,
                })
    }

    #[cfg(windows)]
    pub(super) fn video_audio_exit_pending_active(&self) -> bool {
        self.video_audio_mode_runtime
            .as_ref()
            .is_some_and(|runtime| {
                matches!(
                    runtime.presenter_phase,
                    super::VideoAudioPresenterPhase::Exiting(_)
                        | super::VideoAudioPresenterPhase::HideRequested {
                            after_hidden: super::VideoAudioAfterHidden::ExitToVideo { .. }
                        }
                )
            })
    }

    #[cfg(windows)]
    pub(super) fn cancel_video_audio_viewport_handoff(&mut self, reason: &'static str) {
        let Some(runtime) = self.video_audio_mode_runtime.as_mut() else {
            return;
        };
        if !matches!(
            runtime.presenter_phase,
            super::VideoAudioPresenterPhase::ViewportHandoff { .. }
        ) {
            return;
        }
        runtime.presenter_phase = super::VideoAudioPresenterPhase::HandoffCancelled;
        crate::logger::log(format!(
            "[video-audio] fullscreen viewport handoff cancelled fs_idx={} reason={reason}",
            runtime.fs_idx
        ));
    }

    #[cfg(windows)]
    pub(super) fn cancel_video_audio_viewport_handoff_for_external_foreground(&mut self) {
        let foreground = foreground_observer::foreground_hwnd();
        if super::should_cancel_video_audio_handoff_for_external_foreground(
            foreground,
            foreground_observer::foreground_belongs_to_current_process_strict(),
        ) {
            self.cancel_video_audio_viewport_handoff("external_foreground");
        }
    }

    #[cfg(windows)]
    pub(crate) fn pending_native_video_output_active_for_fs(&self, fs_idx: usize) -> bool {
        self.native_video_source_swap_pending
            .as_ref()
            .is_some_and(|pending| {
                pending.target_idx == fs_idx && !pending.native_output.is_closed()
            })
    }

    #[cfg(windows)]
    pub(crate) fn pending_native_video_output_hwnds_for_fs(
        &self,
        fs_idx: usize,
    ) -> Option<(u64, u64)> {
        self.native_video_source_swap_pending
            .as_ref()
            .filter(|pending| pending.target_idx == fs_idx && !pending.native_output.is_closed())
            .and_then(|pending| {
                let hwnd = pending.native_output.hwnd();
                (hwnd != 0).then_some((hwnd, pending.native_output.hud_hwnd()))
            })
    }

    #[cfg(windows)]
    pub(crate) fn native_video_presenter_hwnd(&self) -> Option<u64> {
        self.fullscreen_idx.and_then(|idx| {
            self.pending_native_video_output_hwnds_for_fs(idx)
                .map(|(hwnd, _)| hwnd)
                .or_else(|| {
                    self.fs_cache.get(&idx).and_then(|entry| match entry {
                        FsCacheEntry::Video { player, .. } => {
                            let hwnd = player.native_presenter_hwnd();
                            (hwnd != 0).then_some(hwnd)
                        }
                        _ => None,
                    })
                })
        })
    }

    #[cfg(windows)]
    pub(super) fn native_video_fullscreen_active_for_main_backdrop(&self) -> bool {
        if self.viewer_session_is_detached_or_switching() {
            return false;
        }
        if !self.viewer_session_blocks_main_window() {
            return false;
        }
        let Some(fs_idx) = self.fullscreen_idx else {
            return false;
        };
        // 音声モードにトグルした動画 (Inc 7) は音楽ビュー (egui) を描くので、動画 backdrop 扱いに
        // しない。これを外さないと update ループが backdrop 分岐に入って main HWND を cloak したまま
        // early-return し、音だけ残って画面が消える (実機バグ、Codex 7d 検証)。
        matches!(self.items.get(fs_idx), Some(GridItem::Video(_)))
            && !self.fs_music_view_active(fs_idx)
    }

    #[cfg(windows)]
    pub(super) fn sync_native_video_iconic_thumbnail(&mut self) {
        let Some(hwnd_raw) = self.main_hwnd else {
            return;
        };
        let detached_or_switching = self.viewer_session_is_detached_or_switching();
        let source = self.fullscreen_idx.and_then(|fs_idx| {
            let is_video = matches!(self.items.get(fs_idx), Some(GridItem::Video(_)));
            let music_view_active = is_video && self.fs_music_view_active(fs_idx);
            // The explicit DWM bitmap exists only because an in-main native presenter
            // covers the main HWND. A detached viewer has its own top-level taskbar
            // preview, so overriding the main HWND would make both previews show the
            // detached video. Passing None below also clears a bitmap left by a
            // main -> detached transition.
            if !main_iconic_video_source_enabled(detached_or_switching, is_video, music_view_active)
            {
                return None;
            }
            // 音声モードにトグルした動画 (Inc 7) は音声ファイル扱いなので DWM タスクバー
            // サムネイル (動画フレーム) を出さない (Codex 7d 検証)。
            if let Some(pending) = self.native_video_source_swap_pending.as_ref() {
                if pending.target_idx == fs_idx && !pending.native_output.is_closed() {
                    return Some(crate::dwm_iconic_thumbnail::VideoIconicSource {
                        path: pending.target_path.clone(),
                        target_secs: 0.0,
                    });
                }
            }
            match self.fs_cache.get(&fs_idx) {
                Some(FsCacheEntry::Video { player, .. }) if player.error().is_none() => {
                    Some(crate::dwm_iconic_thumbnail::VideoIconicSource {
                        path: player.path().clone(),
                        target_secs: player.screenshot_target_secs(),
                    })
                }
                _ => None,
            }
        });
        crate::dwm_iconic_thumbnail::sync_video_source(hwnd_raw as u64, source);
    }

    #[cfg(windows)]
    pub(super) fn sync_native_video_main_chrome(&mut self, active: bool) {
        if active {
            self.native_video_main_chrome_restore_at = None;
            // The black fullscreen/backdrop HWND now covers the transition by itself.
            // Do not recolor the main non-client area here: the DWM caption glyph
            // contrast flip is visible just before the black viewport appears.
            if self.native_video_main_chrome_black {
                let dark = matches!(
                    crate::os_theme::resolve(self.settings.ui_theme),
                    crate::os_theme::ResolvedTheme::Dark
                );
                if let Some(hwnd_raw) = self.main_hwnd {
                    crate::dwm_transitions::restore_window_chrome_for_theme(
                        windows::Win32::Foundation::HWND(hwnd_raw as *mut _),
                        dark,
                    );
                }
                self.native_video_main_chrome_black = false;
            }
            return;
        }
        if active == self.native_video_main_chrome_black {
            return;
        }
        let Some(hwnd_raw) = self.main_hwnd else {
            return;
        };
        let hwnd = windows::Win32::Foundation::HWND(hwnd_raw as *mut _);
        if active {
            crate::dwm_transitions::set_window_chrome_black(hwnd);
        } else {
            let dark = matches!(
                crate::os_theme::resolve(self.settings.ui_theme),
                crate::os_theme::ResolvedTheme::Dark
            );
            crate::dwm_transitions::restore_window_chrome_for_theme(hwnd, dark);
        }
        self.native_video_main_chrome_black = active;
    }

    #[cfg(windows)]
    pub(super) fn sync_native_video_main_cloak(&mut self, cloaked: bool) {
        self.sync_native_video_main_cloak_with(cloaked, self.main_hwnd, |hwnd_raw, cloaked| {
            let hwnd = windows::Win32::Foundation::HWND(hwnd_raw as *mut _);
            crate::dwm_transitions::set_window_cloaked(hwnd, cloaked)
        });
    }

    /// Rendering/presenter preparation only, not an explicit user hide. Pending
    /// board-manager requests survive; tray hide and quit own their cancellation.
    /// Substitute only the HWND source and DWM call for headless handler tests.
    #[cfg(windows)]
    pub(crate) fn sync_native_video_main_cloak_with(
        &mut self,
        cloaked: bool,
        hwnd_raw: Option<isize>,
        set_cloaked: impl FnOnce(isize, bool) -> windows::core::Result<()>,
    ) {
        if cloaked == self.native_video_main_cloaked {
            return;
        }
        let Some(hwnd_raw) = hwnd_raw else {
            crate::logger::log(format!(
                "[native-video] main cloak skipped cloaked={cloaked} hwnd=<none>"
            ));
            return;
        };
        match set_cloaked(hwnd_raw, cloaked) {
            Ok(()) => {
                self.native_video_main_cloaked = cloaked;
                crate::logger::log(format!(
                    "[native-video] main cloak={cloaked} hwnd=0x{hwnd_raw:x}"
                ));
            }
            Err(err) => {
                crate::logger::log(format!(
                    "[native-video] main cloak failed cloaked={cloaked} \
                     hwnd=0x{hwnd_raw:x} err={err:?}"
                ));
            }
        }
    }

    #[cfg(windows)]
    pub(super) fn schedule_native_video_main_chrome_restore(&mut self) {
        if self.native_video_main_chrome_black {
            self.native_video_main_chrome_restore_at =
                Some(std::time::Instant::now() + std::time::Duration::from_millis(80));
        } else {
            self.native_video_main_chrome_restore_at = None;
        }
    }

    #[cfg(windows)]
    pub(super) fn process_native_video_main_chrome_restore(&mut self, ctx: &egui::Context) {
        self.process_pending_main_foreground_reclaim(ctx);

        let Some(deadline) = self.native_video_main_chrome_restore_at else {
            return;
        };
        let now = std::time::Instant::now();
        if self.fullscreen_idx.is_some() || self.fs_viewport_shown {
            self.native_video_main_chrome_restore_at =
                Some(now + std::time::Duration::from_millis(80));
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
            return;
        }
        if now >= deadline {
            self.native_video_main_chrome_restore_at = None;
            self.sync_native_video_main_chrome(false);
        } else {
            ctx.request_repaint_after(
                deadline
                    .saturating_duration_since(now)
                    .min(std::time::Duration::from_millis(16)),
            );
        }
    }

    #[cfg(windows)]
    fn process_pending_main_foreground_reclaim(&mut self, ctx: &egui::Context) {
        self.process_pending_main_foreground_reclaim_with(
            ctx,
            crate::video::native_window::is_window_alive,
            crate::video::native_window::claim_foreground,
        );
    }

    /// Keep the reclaim consumer identical in headless close-route tests; only
    /// native window observations and the foreground request are substituted.
    #[cfg(windows)]
    fn process_pending_main_foreground_reclaim_with(
        &mut self,
        ctx: &egui::Context,
        is_window_alive: impl FnOnce(u64) -> bool,
        claim_foreground: impl FnOnce(u64) -> crate::video::native_window::ForegroundClaimReport,
    ) {
        if !self.pending_main_foreground_reclaim {
            return;
        }

        // foreground 奪還 (条件付き)。close_fullscreen 時点で凍結した条件のみ尊重。
        // Alt+Tab で他アプリが mIV メインと native popup の間に z-order として
        // 割り込んでいた場合、popup destroy 後に他アプリが前面に残るのを防ぐ。
        //
        // chrome 復元は fullscreen viewport hide の DWM 反映を待つが、foreground
        // 奪還まで 80ms 待つと、その間だけ外部ウィンドウが見えることがある。
        let now = std::time::Instant::now();
        // T30 (Claude R3-10): `pending_main_foreground_reclaim_after_hwnd == 0` を
        // 「presenter は既に消えた」と扱うと、ESC で fullscreen を materialize 前に閉じた
        // ケース (= close_fullscreen 時点で presenter HWND がまだ作られていない) で即
        // claim_foreground が発火し、その直後に materialize する presenter の
        // SetForegroundWindow と競合する。
        //
        // 修正: hwnd==0 は「不明状態 (close_fullscreen 時点で未 materialize)」として
        // presenter_destroyed=false 扱いにし、`force_deadline` (close_fullscreen 後 200ms)
        // 経由でのみ reclaim ログを出して skip する。
        //
        // 注意: close_fullscreen 時に hwnd==0 で snapshot した場合、その後 presenter が
        // materialize → destroy しても本コードは hwnd==0 のままなので detect できない
        // (= force_deadline 経由の skip に必ず流れる)。snapshot 時に hwnd!=0 だったケース
        // のみ `is_window_alive` で精密に destroy 検出する。close_fullscreen 後に presenter
        // 側で SetForegroundWindow が走ってもユーザー操作で奪回できるので、これで十分。
        let presenter_destroyed = if self.pending_main_foreground_reclaim_after_hwnd != 0 {
            !is_window_alive(self.pending_main_foreground_reclaim_after_hwnd)
        } else {
            false
        };
        let force_deadline_passed = self
            .pending_main_foreground_reclaim_force_at
            .map(|t| now >= t)
            .unwrap_or(true);
        if presenter_destroyed {
            if let Some(hwnd_raw) = self.main_hwnd {
                let report = claim_foreground(hwnd_raw as u64);
                crate::logger::log(format!(
                    "[native-video] reclaim main foreground hwnd=0x{:x} \
                     foreground=0x{:x} post=0x{:x} attach={} set_foreground={} \
                     set_active={} set_focus={}",
                    hwnd_raw,
                    report.foreground_hwnd,
                    report.post_foreground_hwnd,
                    report.attach_thread_input_ok,
                    report.set_foreground_ok,
                    report.set_active_ok,
                    report.set_focus_ok,
                ));
            }
            self.pending_main_foreground_reclaim = false;
            self.pending_main_foreground_reclaim_after_hwnd = 0;
            self.pending_main_foreground_reclaim_force_at = None;
        } else if force_deadline_passed {
            let status = if self.pending_main_foreground_reclaim_after_hwnd == 0 {
                "unknown (never materialized)"
            } else {
                "still alive"
            };
            crate::logger::log(format!(
                "[native-video] reclaim deadline exceeded, skip claim \
                 presenter_hwnd=0x{:x} status={status}",
                self.pending_main_foreground_reclaim_after_hwnd
            ));
            self.pending_main_foreground_reclaim = false;
            self.pending_main_foreground_reclaim_after_hwnd = 0;
            self.pending_main_foreground_reclaim_force_at = None;
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
    }

    /// 動画 HUD の表示先切替 (デコーダ保持)。`PreparePlacement` / commit / retire で
    /// presenter ウィンドウ (HWND + DComp) だけを作り直す。`source` (デコーダ /
    /// 音声 / clock) は presenter スレッド側で保持されるため、Plan A の
    /// close+reopen で起きていた音声途切れ・別フレーム混入が起きない。
    ///
    /// `native_video_in_window_active` (= 実モード) はここでは**触らない**。presenter が
    /// candidate を publish して `PlacementCommitted` を返したとき
    /// `apply_video_session_switched` で更新する。これにより再構築中も App は
    /// 「実際に画面に出ているウィンドウ」の presentation を指し続け、旧 child HWND を
    /// fullscreen / VST owner と誤認しない
    /// (Codex P1)。`request_id` で遅延イベントの誤適用を防ぐ (Codex P2)。
    #[cfg(windows)]
    pub(super) fn native_video_presentation_switch_source(&self) -> Option<usize> {
        let idx = self.fullscreen_idx?;
        if !matches!(self.items.get(idx), Some(GridItem::Video(_))) {
            return None;
        }
        // S タイルは動画表示の overlay state であり、presenter placement の切替可否とは
        // 独立している。ここへ video_tile_mode_active の gate を追加しないこと。
        Some(idx)
    }

    pub(super) fn toggle_video_window_mode(&mut self) {
        if self.viewer_session_is_detached() {
            crate::logger::log(
                "[native-video] detached F11 ignored by non-context toggle path".to_string(),
            );
            return;
        }
        let current_intent = self.video_presentation_transition.target();
        let target = if matches!(current_intent, ViewerPresentation::MainWindow) {
            ViewerPresentation::Fullscreen
        } else {
            ViewerPresentation::MainWindow
        };
        self.switch_native_video_viewer_presentation(target, true);
    }

    pub(crate) fn toggle_video_window_mode_for_input(&mut self, ctx: &egui::Context) {
        // 7e: 「動画→音声モード」の VST ホスト表示中 (video_audio_vst) にキーボード / リング /
        // ゲームパッドの窓・全画面切替が来たら、presenter を再構築せず VST を畳んで音楽ビュー
        // (波形) へ戻してから still-window toggle に振る。native HUD の ToggleWindowMode 分岐
        // (handle_native_video_output_event) と同じ整合経路にそろえる。これをしないと VST 中は
        // fs_music_view_active=false のため本メソッドが presenter 再構築経路
        // (toggle_video_window_mode) へ流れ、しかも VST を exit しないので、presenter placement /
        // viewer_presentation / video_audio_vst が相互不整合になり、入力ルーティングが詰まって
        // freeze したり、viewer_presentation が Fullscreen 以外に固着して VST ボタンが消えたりする
        // (2026-07-05 実機 fb)。stale な video_audio_vst は fullscreen_idx 一致で弾く。
        #[cfg(windows)]
        if let Some(fs_idx) = self.video_audio_vst.as_ref().map(|s| s.fs_idx) {
            if self.fullscreen_idx == Some(fs_idx) {
                crate::logger::log(format!(
                    "[video-audio-vst] window toggle -> exit VST + still-window toggle (fs_idx={fs_idx})"
                ));
                self.exit_video_audio_vst(ctx, fs_idx);
                self.toggle_egui_viewer_window_mode_for_input(ctx);
                ctx.request_repaint();
                return;
            }
        }
        #[cfg(windows)]
        if let Some(fs_idx) = self.video_audio_mode
            && self.fullscreen_idx == Some(fs_idx)
        {
            crate::logger::log(format!(
                "[video-audio] window toggle while in audio mode -> egui viewer toggle (fs_idx={fs_idx})"
            ));
            self.toggle_egui_viewer_window_mode_for_input(ctx);
            return;
        }
        // 音声ファイルの音楽ビュー: native presenter を持たないので still (egui viewer) の
        // ウィンドウ/全画面トグルへ振る。F11 キー (handle_fs_key_input) と音楽 chrome の
        // window ボタンは既にこの経路だが、ring / ゲームパッド / 右ドラッグの
        // ToggleWindowMode だけが下の toggle_video_window_mode →
        // switch_native_video_viewer_presentation の GridItem::Video ガードで silent no-op に
        // なっていた (review-v2.3.0 P2-5)。detached の音声は helper 内の detached 分岐が
        // borderless トグルに解決するので従来挙動と同じ。
        if let Some(fs_idx) = self.fullscreen_idx
            && self.fs_music_view_active(fs_idx)
        {
            self.toggle_egui_viewer_window_mode_for_input(ctx);
            return;
        }
        if self.viewer_session_is_detached() {
            if self.show_vst3_manager {
                self.toggle_native_video_vst3_gui();
            }
            // タイル overlay は presenter child 側の表示状態であり、host の装飾・サイズ変更と
            // 独立している。仮想フルスクリーン settle 後の child rect 同期でも維持する。
            self.toggle_detached_viewer_borderless_fullscreen(ctx);
            return;
        }
        self.toggle_video_window_mode();
    }

    /// 静止画フルスクリーンのウィンドウ / 全画面 表示を切り替える。
    ///
    /// 静止画は egui の描画先 (embedded CentralPanel ⇔ 専用フルスクリーン
    /// viewport) を切り替えるだけで、動画の Plan B のような presenter
    /// (HWND + DComp) 再構築は不要。設定と実モードフラグを同期フリップし、
    /// 次フレームの `render_fullscreen_viewport` が新モードで描画し直す。
    /// 永続設定 `video_in_window_mode` は動画と共有する単一の「in-window
    /// モード」設定で、動画 HUD のトグルと同じ値を切り替える。
    #[cfg(windows)]
    pub(crate) fn toggle_still_window_mode(&mut self) {
        // The physical input owner belongs to the old rendering viewport, not the new one.
        self.fs_front_pointer = Default::default();
        let in_window = !self.settings.video_in_window_mode;
        let now = std::time::Instant::now();
        crate::dwm_transitions::disable_transitions_for_thread_windows();
        self.settings.video_in_window_mode = in_window;
        self.native_video_in_window_active = in_window;
        self.commit_viewer_presentation(
            if in_window {
                ViewerPresentation::MainWindow
            } else {
                ViewerPresentation::Fullscreen
            },
            "still_window_mode",
        );
        self.publish_effetune_auto_fullscreen();
        if in_window
            && self
                .fullscreen_idx
                .is_some_and(|fs_idx| self.video_audio_mode == Some(fs_idx))
        {
            // MainWindow itself is now the music input owner. A pending fullscreen viewport
            // handoff is terminal, and the presenter can be retired without waiting for a
            // separate viewport focus acknowledgement.
            self.request_video_audio_presenter_hide_without_viewport_handoff();
        }
        if in_window {
            self.still_fullscreen_viewport_enter_suppress_until = None;
        } else {
            if self.fs_holdover_tex.as_deref().is_none_or(|holdover| {
                !holdover.continues_viewer_during_content_teardown()
                    && holdover.navigation_sequence().is_none()
            }) && let Some(fs_idx) = self.fullscreen_idx
                && let Some(unit) = self.capture_fs_display_unit(fs_idx)
            {
                self.fs_holdover_tex =
                    Some(Box::new(crate::app::FsHoldover::PresentationSwitch(unit)));
            }
            self.still_fullscreen_viewport_enter_suppress_until =
                Some(now + std::time::Duration::from_millis(260));
        }
        self.settings.save();
        // embedded → viewport では新 viewport がフォーカスを取るまで数フレーム
        // main にフォーカスが残る。focus 起因の自動クローズ (update() の
        // フォーカスガード) を抑止するため grace を張り直す (open_fullscreen と同じ)。
        self.fs_opened_at = Some(now);
        self.fs_focus_grace_elapsed = false;
        crate::logger::log(format!(
            "[fs] still-image window mode toggled -> in_window={in_window}"
        ));
    }

    /// egui で描く fullscreen viewer (静止画 / 音楽ビュー / 動画→音声モードの波形) の
    /// F11/window ボタンを処理する。
    ///
    /// detached session 中は presentation を MainWindow/Fullscreen へ再解決せず、動画 detached と
    /// 同じく detached 窓自体の borderless を切り替える。非 detached では従来どおり
    /// embedded main window と fullscreen viewport を切り替える。
    #[cfg(windows)]
    pub(crate) fn toggle_egui_viewer_window_mode_for_input(&mut self, ctx: &egui::Context) {
        if self.viewer_session_is_detached() {
            self.toggle_detached_viewer_borderless_fullscreen(ctx);
        } else {
            self.toggle_still_window_mode();
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
    }

    /// reducer の `ApplyPresentation` effect から、native commit 成功後に呼ぶ。
    /// App 側の実モード (`native_video_in_window_active`) を新モードへ更新し、
    /// presenter HWND が作り直されたことに伴う front 同期 / VST owner の再設定を行う。
    /// request generation と candidate generation の照合は reducer が先に完了している。
    ///
    /// **永続設定の保存タイミング (review #4 対応)**: `settings.video_in_window_mode`
    /// は MainWindow / Fullscreen への presenter 確定後だけ更新・保存する。
    /// DetachedWindow は F12 の一時的な別ウィンドウ表示先であり、F11 の
    /// 「ウィンドウ内表示か全画面表示か」という non-detached 側の好みを上書きしない。
    /// toggle 時点で save してしまうと、presenter rebuild 中に crash / Alt+F4 で落ちた場合に
    /// 「ユーザーが見ていない未確定モード」が次回起動時に持ち越される。
    #[cfg(windows)]
    pub(super) fn apply_video_session_switched(
        &mut self,
        presentation: ViewerPresentation,
        independent: bool,
    ) {
        // A same-host maintenance request can complete after its reader was parked.
        // Commit that reader's session without publishing it as the active window.
        let parked_same_host = presentation == ViewerPresentation::DetachedWindow
            && self.viewer_presentation == ViewerPresentation::DetachedWindow
            && self.detached_viewer_window_id().is_some_and(|id| {
                self.detached_window_state_is_parked_live(id)
                    && self.active_detached_window_id() != Some(id)
            });
        if self.viewer_presentation != presentation {
            self.fs_front_pointer = Default::default();
        }
        let in_window = matches!(presentation, ViewerPresentation::MainWindow);
        self.native_video_in_window_active = in_window;
        self.commit_viewer_session(presentation, independent, "video_presentation");
        self.publish_effetune_auto_fullscreen();
        if matches!(presentation, ViewerPresentation::DetachedWindow) {
            let id = self.ensure_detached_viewer_window_id();
            self.ensure_mounted_detached_session_binding(id);
            if !parked_same_host {
                self.begin_active_detached_session(id, super::DetachedSource::Video);
            }
            self.update_detached_window_runtime_flags(id, !independent, "video_presentation");
        }
        self.last_viewer_sync_stamp = if matches!(presentation, ViewerPresentation::DetachedWindow)
        {
            self.fullscreen_idx
                .and_then(|idx| self.viewer_sync_stamp_for_idx(idx))
        } else {
            None
        };
        if parked_same_host {
            crate::logger::log(
                "[native-video] parked same-host presentation committed in owning context",
            );
            return;
        }
        if !matches!(presentation, ViewerPresentation::DetachedWindow)
            && self.settings.video_in_window_mode != in_window
        {
            self.settings.video_in_window_mode = in_window;
            self.settings.save();
        }
        // presenter HWND が作り直されたので front 同期を強制リセットする。新 HWND は
        // publish 済みなので、次の ensure_native_video_front が is_new_hwnd 経路で
        // owner / HUD 登録をやり直す (Codex #4)。
        self.native_video_front_synced_hwnd = 0;
        self.native_video_front_last_raise = None;
        self.native_video_front_recover_after_external_foreground = false;
        if !matches!(presentation, ViewerPresentation::Fullscreen) {
            // in-window / detached viewer では VST を対象外にするため、全画面
            // owner / HUD 登録を解除する (Codex #4)。VST availability / panel は
            // 毎フレームの sync_* で false 化。
            self.dsp_bridge.unregister_fullscreen_owner();
            self.dsp_bridge.set_hud_hwnd(0);
            self.vst_geometry_tracker.clear();
        }
        crate::logger::log(format!(
            "[native-video] presentation switch applied -> {presentation:?}"
        ));
    }

    /// Item departure for a host exchange. Keep the reader's still caches and queues.
    #[cfg(windows)]
    pub(super) fn retire_media_item_for_detached_host_exchange(&mut self, fs_idx: usize) {
        self.save_all_video_resume_positions();
        self.cleanup_normalize_state_for_fs_idx(fs_idx);
        self.close_video_seek_strip(crate::video::seek_strip::SeekStripCloseCause::VideoChanged);
        self.clear_mounted_native_video_pending();
        self.video_audio_mode = None;
        self.video_audio_vst = None;
        self.video_audio_mode_runtime = None;
        self.music_vst_shell = None;
        self.clear_music_view_state();
        self.teardown_video_audio_vst_gui();
        self.fs_cache.remove(&fs_idx);
        self.video_presentation_transition
            .retire_media_output(self.viewer_presentation);
        self.fs_margin_bbox_cache.remove(&fs_idx);
        self.last_loop_pos.remove(&fs_idx);
    }

    /// close イベントの世代トークンが現在の committed 世代以上かを判定する pure ロジック。
    /// `generation < committed` = placement switch で作り直された旧 window 由来の
    /// 遅延 close → stale として棄却する。時間窓 (旧 500ms band-aid) を置き換える因果判定。
    #[cfg(windows)]
    pub(crate) fn native_video_close_generation_is_current(
        generation: u64,
        committed: u64,
    ) -> bool {
        generation >= committed
    }

    /// committed 世代 (呼び出し側が取得済み) と close の世代を照合し、受理すべきかを
    /// ログ付きで返す。`accept_native_video_close` (fs_cache 経路) と source swap drain
    /// (退避中 native_output 経路) の両方から使う共通ロジック。
    #[cfg(windows)]
    fn accept_native_video_close_with_committed(
        committed: u64,
        generation: u64,
        source: &str,
    ) -> bool {
        let accepted = Self::native_video_close_generation_is_current(generation, committed);
        if accepted {
            crate::logger::log(format!(
                "[native-video] accept close source={source} \
                 generation={generation} committed={committed}"
            ));
        } else {
            crate::logger::log(format!(
                "[native-video] reject stale close source={source} \
                 generation={generation} committed={committed}"
            ));
        }
        accepted
    }

    /// 指定 fs_idx の player の committed 世代 (無ければ 0)。
    #[cfg(windows)]
    pub(crate) fn native_video_committed_generation_for(&self, fs_idx: usize) -> u64 {
        self.fs_cache
            .get(&fs_idx)
            .and_then(|entry| match entry {
                FsCacheEntry::Video { player, .. } => player.native_committed_generation(),
                _ => None,
            })
            .unwrap_or(0)
    }

    /// 指定 fs_idx の player の committed 世代を単調非減少で進める。
    /// reducer が `PlacementCommitted` を受理したときに呼ぶ。player 不在なら no-op。
    #[cfg(windows)]
    pub(crate) fn bump_native_video_committed_generation(&self, fs_idx: usize, generation: u64) {
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            player.bump_native_committed_generation(generation);
        }
    }

    /// close イベントを (fs_cache の player が持つ) committed 世代と照合し、受理すべきかを
    /// ログ付きで返す。stale なら `[native-video] reject stale close` を残して false。
    #[cfg(windows)]
    fn accept_native_video_close(&self, fs_idx: usize, generation: u64, source: &str) -> bool {
        let committed = self.native_video_committed_generation_for(fs_idx);
        Self::accept_native_video_close_with_committed(committed, generation, source)
    }

    #[cfg(windows)]
    fn native_video_output_event_is_parked_live_maintenance(
        event: &crate::video::NativeVideoOutputEvent,
    ) -> bool {
        use crate::video::NativeVideoOutputEvent as Ev;
        use crate::video::native_window::NativeVideoWindowEvent as WinEv;

        match event {
            // Placement completion/failure is lifecycle bookkeeping from an in-flight presenter
            // operation, not user input. Dropping it can leave pending switch state stale.
            Ev::PlacementReady { .. }
            | Ev::PlacementCommitted { .. }
            | Ev::PlacementRetired { .. }
            | Ev::PlacementAborted { .. }
            | Ev::PlacementSwitchFailed { .. }
            | Ev::SeekStripPresentation(_) => true,
            // Baseline maintenance excludes user input. The narrow owner-scoped right-drag
            // exception is applied by native_video_output_event_allowed_while_parked_live below.
            Ev::Window(
                WinEv::GeometryChanged { .. }
                | WinEv::DpiChanged { .. }
                | WinEv::RequestRaiseHud
                | WinEv::MouseLeave,
            ) => true,
            Ev::Window(_) => false,
            _ => false,
        }
    }

    #[cfg(windows)]
    pub(crate) fn native_video_output_event_allowed_while_parked_live(
        &self,
        event: &crate::video::NativeVideoOutputEvent,
    ) -> bool {
        use crate::ring_shortcut::{RightDragContext, RightDragMode, RightDragOwner};
        use crate::video::NativeVideoOutputEvent as Ev;
        use crate::video::native_window::{
            NativeVideoMouseButton, NativeVideoWindowEvent as WinEv,
        };

        if Self::native_video_output_event_is_parked_live_maintenance(event) {
            return true;
        }
        let Some(window_id) = self.native_video_parked_live_input_window_id else {
            return false;
        };
        let right_drag_mode = self
            .settings
            .ring_shortcuts
            .right_drag_mode(RightDragContext::VideoFullscreen);
        let right_drag_enabled = matches!(
            right_drag_mode,
            RightDragMode::RingShortcut | RightDragMode::MouseGesture
        );
        match event {
            Ev::Window(WinEv::MouseButton(button)) => {
                right_drag_enabled
                    && button.button == NativeVideoMouseButton::Right
                    && !button.double_click
            }
            Ev::Window(WinEv::MouseMove(_)) => {
                right_drag_enabled
                    && self.right_drag_in_progress_for_owner(
                        RightDragOwner::DetachedWindow(window_id),
                        RightDragContext::VideoFullscreen,
                    )
            }
            _ => false,
        }
    }

    #[cfg(windows)]
    pub(crate) fn native_video_output_event_is_parked_live_left_button(
        event: &crate::video::NativeVideoOutputEvent,
        down: bool,
    ) -> bool {
        use crate::video::NativeVideoOutputEvent as Ev;
        use crate::video::native_window::{
            NativeVideoMouseButton, NativeVideoWindowEvent as WinEv,
        };

        matches!(
            event,
            Ev::Window(WinEv::MouseButton(button))
                if button.button == NativeVideoMouseButton::Left
                    && button.down == down
                    && !button.double_click
        )
    }

    #[cfg(windows)]
    /// While ParkedLive, a command the user deliberately issued asks for the media window to be
    /// activated; anything the renderer, a worker, or a lifecycle transition produced must not.
    ///
    /// The match is exhaustive on purpose. It used to end in `_ => true`, which made "an event we
    /// have not classified" mean "the user clicked a HUD button", so every event added anywhere in
    /// the video subsystem became an activation stealer by default. The seek strip added ten and
    /// three were classified; passive seek-strip layout feedback once pulled the video window in
    /// front of whatever the user had just activated (backlog §1.131). It is now carried inside
    /// `SeekStripPresentation`, which remains maintenance. Adding a variant must cost a decision
    /// here.
    pub(crate) fn native_video_output_event_is_parked_live_hud_click_activation(
        event: &crate::video::NativeVideoOutputEvent,
    ) -> bool {
        use crate::video::NativeVideoOutputEvent as Ev;

        match event {
            // Produced by the renderer, a worker, or a lifecycle transition, so none of these
            // carry user intent. `Window` is raw input, but the left button and the maintenance
            // subset are answered by dedicated predicates before this one is consulted.
            Ev::Window(_)
            | Ev::OverlayInputRouting(_)
            | Ev::Anime4kAdapterReady(_)
            | Ev::Anime4kMeasurementProgress { .. }
            | Ev::Anime4kMeasurementCompleted(_)
            | Ev::PlacementReady { .. }
            | Ev::PlacementCommitted { .. }
            | Ev::PlacementRetired { .. }
            | Ev::PlacementAborted { .. }
            | Ev::PlacementSwitchFailed { .. }
            | Ev::RequestSeekThumbnail { .. }
            | Ev::ClearSeekThumbnail
            | Ev::SeekStripPresentation(_)
            | Ev::VideoScaleSettingsCommitted { .. }
            | Ev::PanoramaWheel { .. }
            | Ev::VideoZoomWheel { .. } => false,
            // Emitted both when the user finishes dragging the VST panel and when a saved position
            // is clamped back inside changed bounds. The drag already requests activation through
            // the left-button path above, so the renderer half must not add a second request.
            Ev::SetVst3PanelPos { .. } => false,
            // No presenter produces this today. Default-deny until one does.
            Ev::SetVst3PanelVisible { .. } => false,
            // Both producers are user input (Ctrl+wheel and the HUD column buttons), but neither
            // has requested activation while parked since R2. Telling them apart needs provenance
            // in the payload, which is a change this fix does not need; see backlog §1.131.
            Ev::TileColumnsDelta { .. } | Ev::NormalWheel { .. } => false,
            // Events that carry their own cause: ask the cause, not the variant. The presenter
            // converts a plain wheel into `NavigateItem`; an explicit strip close carries its
            // own dismissal cause, while transient HUD visibility is classified above.
            Ev::NavigateItem { via_wheel, .. } => !*via_wheel,
            Ev::CloseSeekStrip { cause, .. } => cause.is_user_dismissal(),
            // Native HUD commands the user issued. While ParkedLive the button function stays
            // inert; the click itself requests activation.
            Ev::Seek { .. }
            | Ev::SeekRelative { .. }
            | Ev::SeekMedium { .. }
            | Ev::TouchChromeLearned
            | Ev::PanoramaDrag { .. }
            | Ev::TogglePanorama
            | Ev::CyclePanoramaProjection
            | Ev::SetPanoramaProjection(_)
            | Ev::ResetPanorama
            | Ev::ResetVideoZoom
            | Ev::TileSeek { .. }
            | Ev::OpenSeekStrip { .. }
            | Ev::MoveSeekStrip { .. }
            | Ev::CommitSeekStrip { .. }
            | Ev::SetSeekStripView { .. }
            | Ev::SetSeekStripHeight { .. }
            | Ev::SetSeekPreviewSize { .. }
            | Ev::StepSeekStripRange { .. }
            | Ev::ToggleTileMode
            | Ev::TogglePerfOverlay
            | Ev::ToggleSidePanelMode
            | Ev::ToggleBarLock { .. }
            | Ev::ToggleSeekStripLock { .. }
            | Ev::ToggleClickInfoOpen
            | Ev::CloseInfoPanel
            | Ev::ToggleInfoPanelLock
            | Ev::OpenTouchInfoPanel
            | Ev::DismissTouchSidePanels
            | Ev::ToggleVst3Gui
            | Ev::ToggleAudioMode
            | Ev::SelectAudioTrack { .. }
            | Ev::SetDeinterlaceMode { .. }
            | Ev::CloseFullscreen { .. }
            | Ev::ToggleWindowMode
            | Ev::ToggleDisplayMirror
            | Ev::ToggleDetachedViewerMode
            | Ev::SetVst3VideoCompact { .. }
            | Ev::Vst3ShowSlotGui { .. }
            | Ev::Vst3HideSlotGui { .. }
            | Ev::Vst3SetBypass { .. }
            | Ev::Vst3LoadChainSlot { .. }
            | Ev::Vst3SaveChainSlot { .. }
            | Ev::VideoAdjustLoadSlot { .. }
            | Ev::VideoAdjustSaveSlot { .. }
            | Ev::SeekToStartAndPlay
            | Ev::TogglePlay
            | Ev::ToggleMute
            | Ev::ToggleLoop
            | Ev::ToggleContinuous
            | Ev::SetVolume { .. }
            | Ev::SetVideoAdjustments { .. }
            | Ev::RequestVideoScaleSettings { .. }
            | Ev::SetVideoAnime4kBudget { .. }
            | Ev::RemeasureVideoAnime4k
            | Ev::SetPlaybackSpeed { .. }
            | Ev::CopyFrameToClipboard
            | Ev::FrameStep { .. }
            | Ev::AddBookmarkCurrent
            | Ev::AddBookmarkAt { .. }
            | Ev::SetPinAt { .. }
            | Ev::JumpMarker { .. }
            | Ev::SaveFrameToFile
            | Ev::SetBookmarkTitle { .. }
            | Ev::DeleteBookmark { .. }
            | Ev::DeletePin
            | Ev::BulkAddBookmarks { .. }
            | Ev::ExportBookmarksToClipboard { .. }
            | Ev::ClearAllBookmarksForCurrent
            | Ev::OpenExternalUrl { .. }
            | Ev::SetRating { .. }
            | Ev::ToggleTag { .. }
            | Ev::AddTag { .. }
            | Ev::RemoveTag { .. }
            | Ev::OpenTagViewForTag { .. }
            | Ev::ToggleNormalize
            | Ev::DisableNormalize
            | Ev::CancelNormalizeScan => true,
        }
    }

    #[cfg(windows)]
    /// Baseline ParkedLive input block used while remote control owns local input. The passive
    /// right-drag exception is intentionally applied only by the owner-aware filter above.
    pub(crate) fn native_video_output_event_blocked_while_parked_live(
        event: &crate::video::NativeVideoOutputEvent,
    ) -> bool {
        !Self::native_video_output_event_is_parked_live_maintenance(event)
            && !Self::native_video_output_event_is_parked_live_left_button(event, true)
            && !Self::native_video_output_event_is_parked_live_left_button(event, false)
    }

    #[cfg(windows)]
    fn queue_native_video_parked_live_activation_request(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        window_id: u64,
        reason: &'static str,
    ) {
        if !self
            .native_video_parked_live_activation_requests
            .contains(&window_id)
        {
            let request = self.detached_activation_request(
                ctx,
                window_id,
                super::DetachedActivationSource::NativeMedia,
            );
            self.accept_discrete_detached_activation(ctx, request);
            self.native_video_parked_live_activation_requests
                .push(window_id);
            ctx.request_repaint();
            crate::logger::log(format!(
                "[native-video] parked-live activation queued: idx={fs_idx} \
                 window_id={window_id} reason={reason}"
            ));
        }
    }

    #[cfg(windows)]
    pub(crate) fn native_video_event_blocked_by_parked_live_filter(
        &self,
        event: &crate::video::NativeVideoOutputEvent,
    ) -> bool {
        self.native_video_parked_live_input_window_id.is_some()
            && !self.native_video_output_event_allowed_while_parked_live(event)
            && !Self::native_video_output_event_is_parked_live_left_button(event, true)
            && !Self::native_video_output_event_is_parked_live_left_button(event, false)
    }

    #[cfg(windows)]
    fn seek_strip_session_stamp_is_current(
        &self,
        fs_idx: usize,
        stamp: crate::video::seek_strip::SeekStripSessionEventStamp,
        allow_suspended: bool,
    ) -> bool {
        let VideoSeekStripRuntime::Open(session) = &self.video_seek_strip_runtime else {
            return false;
        };
        if session.owner_fs_idx != fs_idx
            || session.items_generation != self.items_generation
            || session.session_id != stamp.session_id
            || (!allow_suspended
                && session.presentation == VideoSeekStripPresentationState::Suspended)
        {
            return false;
        }
        let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) else {
            return false;
        };
        let current_generation = player.native_committed_generation().unwrap_or(0).max(1);
        player.native_source_epoch() == Some(session.source_epoch)
            && current_generation == stamp.generation
            && crate::path_key::eq_keep_drive(player.path(), &session.video_path)
    }

    fn seek_strip_event_stamp_is_current(
        &self,
        fs_idx: usize,
        stamp: crate::video::seek_strip::SeekStripEventStamp,
        allow_suspended: bool,
    ) -> bool {
        self.seek_strip_session_stamp_is_current(
            fs_idx,
            crate::video::seek_strip::SeekStripSessionEventStamp {
                session_id: stamp.session_id,
                generation: stamp.generation,
            },
            allow_suspended,
        ) && matches!(
            &self.video_seek_strip_runtime,
            VideoSeekStripRuntime::Open(session)
                if session.layout_revision == stamp.layout_revision
        )
    }

    fn native_video_generation_is_exact_current(&self, fs_idx: usize, generation: u64) -> bool {
        self.fs_cache.get(&fs_idx).is_some_and(|entry| match entry {
            FsCacheEntry::Video { player, .. } => {
                player.native_committed_generation().unwrap_or(0).max(1) == generation
            }
            _ => false,
        })
    }

    fn seek_strip_expected_session_is_current(
        &self,
        fs_idx: usize,
        generation: u64,
        expected: Option<crate::video::seek_strip::SeekStripEventStamp>,
    ) -> bool {
        match expected {
            Some(stamp) => {
                stamp.generation == generation
                    && self.seek_strip_event_stamp_is_current(fs_idx, stamp, false)
            }
            None => {
                matches!(self.video_seek_strip_runtime, VideoSeekStripRuntime::Closed)
                    && self.native_video_generation_is_exact_current(fs_idx, generation)
            }
        }
    }

    #[cfg(all(windows, any(test, not(feature = "test-script"))))]
    pub(super) fn handle_native_video_output_event(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        source_epoch: u64,
        event: crate::video::NativeVideoOutputEvent,
    ) -> Option<super::DetachedCloseOwner> {
        self.handle_native_video_output_event_inner(
            ctx,
            fs_idx,
            source_epoch,
            event,
            #[cfg(feature = "test-script")]
            None,
        )
    }

    #[cfg(all(windows, feature = "test-script"))]
    pub(super) fn handle_native_video_output_event_with_ui_smoke_dispatch(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        source_epoch: u64,
        event: crate::video::NativeVideoOutputEvent,
        dispatch: Option<crate::video::native_ui_smoke::NativeUiSmokeButtonDispatchMetadata>,
    ) -> Option<super::DetachedCloseOwner> {
        self.handle_native_video_output_event_inner(ctx, fs_idx, source_epoch, event, dispatch)
    }

    #[cfg(windows)]
    fn handle_native_video_output_event_inner(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        source_epoch: u64,
        event: crate::video::NativeVideoOutputEvent,
        #[cfg(feature = "test-script")] dispatch: Option<
            crate::video::native_ui_smoke::NativeUiSmokeButtonDispatchMetadata,
        >,
    ) -> Option<super::DetachedCloseOwner> {
        #[cfg(feature = "test-script")]
        let actual_ui_smoke_output = self.fs_cache.get(&fs_idx).and_then(|entry| match entry {
            FsCacheEntry::Video { player, .. } => player.native_ui_smoke_output_id(),
            _ => None,
        });
        #[cfg(feature = "test-script")]
        let mut ui_smoke_dispatch_guard =
            crate::video::native_ui_smoke::NativeUiSmokeAppDispatchGuard::new(
                dispatch,
                actual_ui_smoke_output,
                source_epoch,
                matches!(&event, crate::video::NativeVideoOutputEvent::TogglePanorama),
            );
        // native video window は winit 管理外の独立 HWND / egui Context である。
        // raw key の text-input 抑止と IME 判定は `NativeOverlayInputRouting` が command / event
        // 発行前に所有する。ここから先で App viewport の `ime_input_active()` を再適用すると、
        // 別 viewport の composition が native の明示クリック・bookmark command・pointer event を
        // 無関係に破棄するため、target/epoch だけを検証する。
        if self.fullscreen_idx != Some(fs_idx) {
            crate::logger::log(format!(
                "[native-video] stale overlay event ignored: event_idx={fs_idx} current={:?}",
                self.fullscreen_idx
            ));
            return None;
        }
        if let crate::video::NativeVideoOutputEvent::Window(
            crate::video::native_window::NativeVideoWindowEvent::MouseButton(mouse),
        ) = &event
            && !mouse.down
            && matches!(
                mouse.button,
                crate::video::native_window::NativeVideoMouseButton::Extra1
                    | crate::video::native_window::NativeVideoMouseButton::Extra2
            )
        {
            // Render already accepted this HWND generation. Releases terminate an
            // App-owned hold regardless of the overlay state that changed after DOWN.
            crate::mouse_seek_debug::log_app_received(match &event {
                crate::video::NativeVideoOutputEvent::Window(window) => window,
                _ => unreachable!(),
            });
            let released = self.release_native_video_mouse_seek_hold(fs_idx, source_epoch, mouse);
            crate::mouse_seek_debug::log_app_mouse(
                mouse.receipt,
                if released {
                    "release_hold"
                } else {
                    "release_unmatched"
                },
            );
            return None;
        }
        if self.remote_session_blocks_local_control()
            && Self::native_video_output_event_blocked_while_parked_live(&event)
        {
            crate::logger::log(
                "[native-video] user input ignored while remote session owns local controls",
            );
            return None;
        }
        if let Some(window_id) = self.native_video_parked_live_input_window_id {
            if Self::native_video_output_event_is_parked_live_left_button(&event, true) {
                self.native_video_parked_live_left_down_window_id = Some(window_id);
                crate::logger::log(format!(
                    "[native-video] parked-live left-down captured: idx={fs_idx} window_id={window_id}"
                ));
                return None;
            }
            if Self::native_video_output_event_is_parked_live_left_button(&event, false) {
                if self.native_video_parked_live_left_down_window_id == Some(window_id) {
                    self.queue_native_video_parked_live_activation_request(
                        ctx,
                        fs_idx,
                        window_id,
                        "left_click",
                    );
                }
                self.native_video_parked_live_left_down_window_id = None;
                return None;
            }
            if Self::native_video_output_event_is_parked_live_hud_click_activation(&event) {
                self.native_video_parked_live_left_down_window_id = None;
                self.queue_native_video_parked_live_activation_request(
                    ctx,
                    fs_idx,
                    window_id,
                    "hud_command",
                );
                crate::logger::log(format!(
                    "[native-video] parked-live hud command converted to activation: \
                     idx={fs_idx} window_id={window_id} event={event:?}"
                ));
                return None;
            }
            if self.native_video_event_blocked_by_parked_live_filter(&event) {
                crate::logger::log(format!(
                    "[native-video] parked-live passive event ignored: idx={fs_idx} window_id={window_id} event={event:?}"
                ));
                return None;
            }
        }
        // 音声 VST シェル (Inc 6 ②-3): close / VST トグルはモード離脱に振り、動画専用イベントは
        // no-op にする。attach した native 出力は epoch=0 の単一 source なので epoch チェックの
        // 前に処理してよい (source swap を使わない)。
        if self
            .music_vst_shell
            .as_ref()
            .is_some_and(|s| s.fs_idx == fs_idx)
        {
            use crate::video::NativeVideoOutputEvent as Ev;
            use crate::video::native_window::NativeVideoWindowEvent as WinEv;
            // フルスクリーン / ウィンドウ 切替ボタン: 動画と同じく「ウィンドウモードに切替 +
            // VST モードを抜ける」。シェルを抜けて egui 音楽ビューへ戻り、ウィンドウ表示に切替える。
            if matches!(event, Ev::ToggleWindowMode) {
                self.exit_music_vst_shell();
                self.toggle_egui_viewer_window_mode_for_input(ctx);
                ctx.request_repaint();
                return None;
            }
            // × / native close: 動画と同じくフルスクリーンを閉じて一覧へ戻る (VST ボタンは
            // 「VST モードを抜けて音楽ビューへ戻る」で役割分担。× は完全に閉じる)。
            if matches!(event, Ev::CloseFullscreen { .. })
                || matches!(&event, Ev::Window(w) if matches!(w, WinEv::CloseRequested { .. }))
            {
                let result = self.handle_fullscreen_close_request_immediate();
                ctx.request_repaint();
                return result.detached_close_owner;
            }
            // VST ボタン: VST モードを抜けて音楽ビューへ戻る (フルスクリーンは維持)。
            if matches!(event, Ev::ToggleVst3Gui) {
                self.exit_music_vst_shell();
                ctx.request_repaint();
                return None;
            }
            if !Self::native_event_allowed_in_music_shell(&event) {
                return None;
            }
        }
        // 7e: 「動画→音声モード」の VST ホスト表示中 (presenter を un-hide して VST owner に
        // している) は、VST ボタン / ♪ (音声モード) ボタン / ウィンドウ切替を「VST ホストを畳んで
        // 音楽ビュー (波形) へ戻る」に振る。× / close は下の通常 close 経路へフォールスルーして
        // フルスクリーンを閉じる。他の再生系イベント (seek/volume/nav 等) は通常動画として処理する。
        // これらは source 非依存の UI トグルなので epoch チェックの前に処理してよい (music_vst_shell
        // と同じ)。exit_video_audio_vst は presenter を re-hide するだけで drop しない。
        if self.video_audio_vst_active_for(fs_idx) {
            use crate::video::NativeVideoOutputEvent as Ev;
            match &event {
                Ev::ToggleVst3Gui => {
                    self.exit_video_audio_vst(ctx, fs_idx);
                    ctx.request_repaint();
                    return None;
                }
                Ev::ToggleAudioMode => {
                    let outcome = self.toggle_video_audio_mode(
                        ctx,
                        fs_idx,
                        VideoAudioEnterSource::NativeOutputEvent,
                    );
                    debug_assert_eq!(outcome, VideoAudioToggleOutcome::ExitedVst);
                    ctx.request_repaint();
                    return None;
                }
                Ev::ToggleWindowMode => {
                    self.exit_video_audio_vst(ctx, fs_idx);
                    self.toggle_egui_viewer_window_mode_for_input(ctx);
                    ctx.request_repaint();
                    return None;
                }
                _ => {}
            }
        }
        let resolved_normal_wheel = match &event {
            crate::video::NativeVideoOutputEvent::NormalWheel { delta } => self
                .settings
                .ring_shortcuts
                .video_normal_wheel_action
                .resolve(*delta as f32),
            _ => None,
        };
        let current_epoch = self.fs_cache.get(&fs_idx).and_then(|entry| match entry {
            FsCacheEntry::Video { player, .. } => player.native_source_epoch(),
            _ => None,
        });
        if current_epoch != Some(source_epoch) {
            // **NavigateItem は epoch mismatch を許容する** (Codex 第 13 ラウンド指摘、
            // 2026-05-26 実機 fb の主犯)。
            //
            // ホイール A→B 切替直後、`NativeVideoOutput::switch_source` は player の
            // native_source_epoch を即座に進めるが、presenter thread が `SwitchSource`
            // コマンドを処理して新 source_epoch で events を emit するまで遅延がある。
            // この skew window 中に HUD の前/次項目ボタンを押すと、event は旧 epoch で
            // stamp されて発射されるが、player 側の current_epoch は既に新 epoch に
            // 進んでいるため epoch mismatch で silent drop されていた。
            //
            // `NavigateItem { delta, .. }` は source 非依存の汎用コマンドで、現在の
            // fullscreen_idx (= 既にチェック済み) + delta だけで意味が完結する。
            // epoch mismatch があっても安全に dispatch 可能なので bypass する。
            // 他の source-specific コマンド (Seek / SetVolume / SetPlaybackSpeed 等) は
            // 引き続き epoch reject (= 旧 source への操作が新 source に当たらないように)。
            if matches!(
                event,
                crate::video::NativeVideoOutputEvent::NavigateItem { .. }
                    | crate::video::NativeVideoOutputEvent::ToggleSidePanelMode
                    | crate::video::NativeVideoOutputEvent::ToggleBarLock { .. }
                    | crate::video::NativeVideoOutputEvent::ToggleClickInfoOpen
                    | crate::video::NativeVideoOutputEvent::CloseInfoPanel
                    | crate::video::NativeVideoOutputEvent::ToggleInfoPanelLock
                    | crate::video::NativeVideoOutputEvent::OpenTouchInfoPanel
                    | crate::video::NativeVideoOutputEvent::DismissTouchSidePanels
                    | crate::video::NativeVideoOutputEvent::SetVideoAdjustments { .. }
            ) || matches!(
                resolved_normal_wheel,
                Some(crate::ring_shortcut::VideoNormalWheelResolvedAction::NavigateDelta(_))
            ) {
                // fall through: NavigateItem は dispatch 続行
            } else {
                crate::logger::log(format!(
                    "[native-video] stale overlay event ignored: event_idx={fs_idx} event_epoch={source_epoch} current_epoch={current_epoch:?}"
                ));
                return None;
            }
        }
        match event {
            crate::video::NativeVideoOutputEvent::SetDeinterlaceMode { mode } => {
                let changed = self.fs_cache.get(&fs_idx).is_some_and(|entry| {
                    matches!(entry, FsCacheEntry::Video { player, .. }
                        if player.set_deinterlace_mode(mode))
                });
                if changed {
                    self.sync_native_video_metadata(fs_idx);
                    self.request_native_video_hud_repaint(ctx);
                }
            }
            crate::video::NativeVideoOutputEvent::SelectAudioTrack { stream_index } => {
                let valid = self.fs_cache.get(&fs_idx).is_some_and(|entry| {
                    matches!(entry,
                    FsCacheEntry::Video { player, .. } if player.info().is_some_and(|info|
                        info.audio_tracks.iter().any(|track| track.stream_index == stream_index)))
                });
                if valid {
                    self.select_video_audio_track(fs_idx, stream_index);
                    self.sync_native_video_metadata(fs_idx);
                    self.request_native_video_hud_repaint(ctx);
                }
            }
            crate::video::NativeVideoOutputEvent::OverlayInputRouting(_) => {
                debug_assert!(false, "routing snapshots are consumed by NativeVideoOutput");
            }
            crate::video::NativeVideoOutputEvent::Anime4kAdapterReady(adapter) => {
                self.native_video_anime4k_adapter = Some(adapter);
                if self.settings.video_scale_filter == crate::settings::VideoScaleFilter::Anime {
                    self.request_native_video_scale_settings(
                        fs_idx,
                        self.settings.video_scale_filter,
                        self.settings.video_downscale_smoothing_percent,
                        crate::video::VideoScaleChangeOrigin::Panel,
                    );
                }
            }
            crate::video::NativeVideoOutputEvent::Anime4kMeasurementProgress {
                completed,
                point,
            } => {
                crate::logger::log(format!(
                    "[native-video] Anime4K measurement progress={}/{} variant={} source={}x{} gpu_us={}",
                    completed,
                    crate::video::anime4k_policy::VIDEO_ANIME4K_MEASUREMENT_TOTAL,
                    point.variant.label(),
                    point.source_width,
                    point.source_height,
                    point.gpu_time_us,
                ));
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "native_presenter",
                        "video_anime4k_measurement",
                        None,
                        0,
                        &[
                            ("completed", serde_json::Value::from(completed)),
                            (
                                "total",
                                serde_json::Value::from(
                                    crate::video::anime4k_policy::VIDEO_ANIME4K_MEASUREMENT_TOTAL,
                                ),
                            ),
                            ("variant", serde_json::Value::from(point.variant.label())),
                            ("source_width", serde_json::Value::from(point.source_width)),
                            (
                                "source_height",
                                serde_json::Value::from(point.source_height),
                            ),
                            ("output_width", serde_json::Value::from(point.output_width)),
                            (
                                "output_height",
                                serde_json::Value::from(point.output_height),
                            ),
                            ("gpu_time_us", serde_json::Value::from(point.gpu_time_us)),
                        ],
                    );
                }
                if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                    player.set_native_anime4k_state(
                        self.settings.video_anime4k_budget,
                        crate::video::native_presenter::NativeVideoAnime4kStatus::Measuring {
                            completed,
                            total: crate::video::anime4k_policy::VIDEO_ANIME4K_MEASUREMENT_TOTAL,
                        },
                    );
                }
            }
            crate::video::NativeVideoOutputEvent::Anime4kMeasurementCompleted(result) => {
                match result {
                    Ok(cache) => {
                        self.native_video_anime4k_adapter = Some(cache.adapter.clone());
                        self.settings.video_anime4k_measurement = Some(cache);
                        self.settings.save();
                        if self.settings.video_scale_filter
                            == crate::settings::VideoScaleFilter::Anime
                        {
                            self.request_native_video_scale_settings(
                                fs_idx,
                                self.settings.video_scale_filter,
                                self.settings.video_downscale_smoothing_percent,
                                crate::video::VideoScaleChangeOrigin::Panel,
                            );
                        }
                    }
                    Err(error) => {
                        crate::logger::log(format!(
                            "[native-video] Anime4K measurement failed: {error}"
                        ));
                        if self.settings.video_scale_filter
                            == crate::settings::VideoScaleFilter::Anime
                        {
                            self.log_native_video_anime4k_fallback(
                                crate::video::anime4k_policy::VideoAnime4kFallbackReason::MeasurementFailed,
                            );
                            if let Some(FsCacheEntry::Video { player, .. }) =
                                self.fs_cache.get(&fs_idx)
                            {
                                player.set_native_anime4k_state(
                                    self.settings.video_anime4k_budget,
                                    crate::video::native_presenter::NativeVideoAnime4kStatus::Failed,
                                );
                            }
                        }
                    }
                }
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::Window(event) => {
                return self.handle_native_video_window_event(ctx, fs_idx, event);
            }
            crate::video::NativeVideoOutputEvent::Seek { target_secs } => {
                self.handle_native_video_seek_command(ctx, fs_idx, target_secs);
                if self.recenter_video_seek_strip_for_absolute_seek(fs_idx, target_secs) {
                    self.sync_native_video_seek_strip(ctx, fs_idx);
                }
            }
            crate::video::NativeVideoOutputEvent::SeekRelative { delta_secs } => {
                self.native_video_seek_relative_with_hint(fs_idx, delta_secs);
            }
            crate::video::NativeVideoOutputEvent::SeekMedium { forward } => {
                let seconds = self
                    .settings
                    .video_seek_seconds(crate::settings::VideoSeekStep::Medium);
                self.native_video_seek_relative_with_hint(
                    fs_idx,
                    if forward { seconds } else { -seconds },
                );
            }
            crate::video::NativeVideoOutputEvent::TouchChromeLearned => {
                if !self.settings.touch_video_chrome_learned {
                    self.settings.touch_video_chrome_learned = true;
                    self.settings.save();
                    self.sync_native_video_metadata(fs_idx);
                }
                ctx.request_repaint();
            }
            crate::video::NativeVideoOutputEvent::PanoramaDrag {
                delta_points,
                viewport_height_points,
            } => {
                self.apply_native_video_panorama_drag(
                    ctx,
                    fs_idx,
                    delta_points,
                    viewport_height_points,
                );
            }
            crate::video::NativeVideoOutputEvent::PanoramaWheel { delta } => {
                self.apply_native_video_panorama_wheel(ctx, fs_idx, delta);
            }
            crate::video::NativeVideoOutputEvent::VideoZoomWheel {
                delta,
                pointer_points,
            } => {
                self.apply_native_video_zoom_wheel(ctx, fs_idx, delta, pointer_points);
            }
            crate::video::NativeVideoOutputEvent::TogglePanorama => {
                #[cfg(feature = "test-script")]
                let ui_smoke_before = crate::video::native_ui_smoke::NativeUiSmokeAppEffect {
                    panorama_active: self.is_panorama_mode_active(fs_idx),
                    video_zoom_scale: self.video_zoom_state.map(|state| state.scale()),
                };
                self.toggle_native_video_display_mode_for_input(ctx, fs_idx);
                #[cfg(feature = "test-script")]
                ui_smoke_dispatch_guard.complete(
                    ui_smoke_before,
                    crate::video::native_ui_smoke::NativeUiSmokeAppEffect {
                        panorama_active: self.is_panorama_mode_active(fs_idx),
                        video_zoom_scale: self.video_zoom_state.map(|state| state.scale()),
                    },
                );
            }
            crate::video::NativeVideoOutputEvent::CyclePanoramaProjection => {
                if self.native_video_panorama_input_active(fs_idx)
                    && self.cycle_panorama_projection().is_some()
                {
                    self.sync_native_video_panorama_state(fs_idx);
                    self.request_native_video_hud_repaint(ctx);
                }
            }
            crate::video::NativeVideoOutputEvent::SetPanoramaProjection(projection) => {
                if self.native_video_panorama_input_active(fs_idx)
                    && self.set_panorama_projection(projection).is_some()
                {
                    self.sync_native_video_panorama_state(fs_idx);
                    self.request_native_video_hud_repaint(ctx);
                }
            }
            crate::video::NativeVideoOutputEvent::ResetPanorama => {
                self.reset_native_video_panorama(ctx, fs_idx);
            }
            crate::video::NativeVideoOutputEvent::ResetVideoZoom => {
                self.reset_native_video_zoom(ctx, fs_idx);
            }
            crate::video::NativeVideoOutputEvent::TileSeek { target_secs } => {
                self.handle_native_video_tile_seek_command(ctx, fs_idx, target_secs);
            }
            crate::video::NativeVideoOutputEvent::NavigateItem { delta, .. } => {
                self.navigate_native_video_fullscreen(ctx, fs_idx, delta);
            }
            crate::video::NativeVideoOutputEvent::NormalWheel { .. } => match resolved_normal_wheel
            {
                Some(crate::ring_shortcut::VideoNormalWheelResolvedAction::NavigateDelta(
                    delta,
                )) => self.navigate_native_video_fullscreen(ctx, fs_idx, delta),
                Some(crate::ring_shortcut::VideoNormalWheelResolvedAction::VolumeStep(step)) => {
                    if self.normalize_scan_is_modal_for_current_player(fs_idx) {
                        return None;
                    }
                    let new_volume = self.fs_cache.get(&fs_idx).and_then(|entry| match entry {
                        FsCacheEntry::Video { player, .. } => {
                            let volume = crate::settings::step_video_volume_by_fader_key_step(
                                player.volume(),
                                step,
                            );
                            player.set_volume(volume);
                            Some(volume)
                        }
                        _ => None,
                    });
                    if let Some(volume) = new_volume {
                        self.settings.video_volume = volume;
                        self.settings.save();
                    }
                }
                None => {}
            },
            crate::video::NativeVideoOutputEvent::TileColumnsDelta { delta } => {
                self.adjust_native_video_tile_columns(ctx, fs_idx, delta);
            }
            crate::video::NativeVideoOutputEvent::RequestSeekThumbnail {
                target_secs,
                bar_width_points,
                pixels_per_point,
            } => {
                self.handle_native_video_request_seek_thumbnail(
                    fs_idx,
                    target_secs,
                    bar_width_points,
                    pixels_per_point,
                );
            }
            crate::video::NativeVideoOutputEvent::ClearSeekThumbnail => {
                // T35: hover が外れた。pump_native_hover_thumbnail の永久リトライを止める
                if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                    player.clear_native_hover_thumbnail();
                }
            }
            crate::video::NativeVideoOutputEvent::OpenSeekStrip { generation } => {
                if !self.native_video_generation_is_exact_current(fs_idx, generation) {
                    return None;
                }
                if self.open_video_seek_strip(fs_idx) {
                    self.mark_native_video_hud_activity(ctx);
                    self.sync_native_video_seek_strip(ctx, fs_idx);
                }
            }
            crate::video::NativeVideoOutputEvent::CloseSeekStrip { cause, stamp } => {
                if !self.seek_strip_session_stamp_is_current(fs_idx, stamp, true) {
                    return None;
                }
                self.close_video_seek_strip(cause);
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::MoveSeekStrip { center, stamp } => {
                if !self.seek_strip_event_stamp_is_current(fs_idx, stamp, false) {
                    return None;
                }
                // 全体表示の帯は動かない。表示範囲を切り替えた直後に届く 1 つ前の帯からの
                // 移動を当てると、固定しているはずの中身が 1 フレームだけ流れる。
                if let VideoSeekStripRuntime::Open(session) = &mut self.video_seek_strip_runtime
                    && session.span == crate::video::seek_strip_layout::SeekStripSpan::Window
                    && center.mode() == session.center.mode()
                    && center
                        .time_secs(match &session.axis {
                            VideoSeekStripAxisState::Ready(axis) => Some(axis.as_ref()),
                            _ => None,
                        })
                        .is_some()
                {
                    if matches!(session.drag_state, VideoSeekStripDragState::Idle) {
                        session.drag_state = VideoSeekStripDragState::Dragging;
                    }
                    session.center = center;
                    Self::request_video_seek_strip_window(
                        session,
                        StripThumbnailRequestTrigger::UserInteraction,
                    );
                    self.sync_native_video_seek_strip(ctx, fs_idx);
                }
            }
            crate::video::NativeVideoOutputEvent::CommitSeekStrip { center, stamp } => {
                if !self.seek_strip_event_stamp_is_current(fs_idx, stamp, false) {
                    return None;
                }
                let target_secs = match &mut self.video_seek_strip_runtime {
                    VideoSeekStripRuntime::Open(session)
                        if center.mode() == session.center.mode() =>
                    {
                        let target_secs = center
                            .time_secs(match &session.axis {
                                VideoSeekStripAxisState::Ready(axis) => Some(axis.as_ref()),
                                VideoSeekStripAxisState::Resolving { .. } => None,
                            })
                            .map(|target_secs| target_secs.clamp(0.0, session.duration_secs));
                        // 全体表示では、届いた位置は「指した時刻」であって新しい中心では
                        // ない。中心は導出値なので `pin_whole_center` に任せる。
                        if session.span == crate::video::seek_strip_layout::SeekStripSpan::Window {
                            session.center = center;
                        }
                        session.drag_state = VideoSeekStripDragState::Idle;
                        session.last_follow_recenter_at = Some(std::time::Instant::now());
                        // 全体表示は帯をドラッグできないため、クリック/ドラッグ確定そのものを
                        // 同一窓の時間切れセルを再生成できる利用者操作として扱う。
                        Self::request_video_seek_strip_window(
                            session,
                            StripThumbnailRequestTrigger::UserInteraction,
                        );
                        target_secs
                    }
                    _ => None,
                };
                if let Some(target_secs) = target_secs
                    && let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx)
                {
                    player.seek_immediate(
                        target_secs,
                        crate::video::SeekPlayback::PreserveIntent,
                        crate::video::SeekOrigin::User,
                    );
                    self.mark_native_video_hud_activity(ctx);
                    self.apply_loop_mode_to_player(fs_idx);
                }
                self.sync_native_video_seek_strip(ctx, fs_idx);
            }
            crate::video::NativeVideoOutputEvent::SetSeekStripView {
                view,
                generation,
                expected,
            } => {
                if !self.seek_strip_expected_session_is_current(fs_idx, generation, expected) {
                    return None;
                }
                if self.set_video_seek_strip_view(fs_idx, view) {
                    self.mark_native_video_hud_activity(ctx);
                    self.sync_native_video_seek_strip(ctx, fs_idx);
                }
            }
            crate::video::NativeVideoOutputEvent::SetSeekStripHeight {
                height,
                generation,
                expected,
            } => {
                if !self.seek_strip_expected_session_is_current(fs_idx, generation, expected) {
                    return None;
                }
                if self.set_video_seek_strip_height(fs_idx, height) {
                    self.mark_native_video_hud_activity(ctx);
                    self.sync_native_video_seek_strip(ctx, fs_idx);
                }
            }
            crate::video::NativeVideoOutputEvent::SetSeekPreviewSize {
                size,
                generation,
                expected,
            } => {
                if !self.seek_strip_expected_session_is_current(fs_idx, generation, expected) {
                    return None;
                }
                if self.set_video_seek_preview_size(fs_idx, size) {
                    self.mark_native_video_hud_activity(ctx);
                }
            }
            crate::video::NativeVideoOutputEvent::StepSeekStripRange { steps, stamp } => {
                if !self.seek_strip_event_stamp_is_current(fs_idx, stamp, false) {
                    return None;
                }
                if self.step_video_seek_strip_ranges(fs_idx, &steps) {
                    self.mark_native_video_hud_activity(ctx);
                    self.sync_native_video_seek_strip(ctx, fs_idx);
                }
            }
            crate::video::NativeVideoOutputEvent::SeekStripPresentation(presentation) => {
                let (stamp, visible, window) = match presentation {
                    crate::video::seek_strip::SeekStripPresentationEvent::Hidden(stamp) => {
                        (stamp, false, None)
                    }
                    crate::video::seek_strip::SeekStripPresentationEvent::Visible {
                        stamp,
                        window,
                    } => (stamp, true, window),
                };
                if !self.seek_strip_session_stamp_is_current(fs_idx, stamp, true) {
                    crate::logger::log(format!(
                        "[video-seek-strip] reject presented update: idx={fs_idx} session={} generation={} visible={visible}",
                        stamp.session_id.0, stamp.generation
                    ));
                    return None;
                }
                let mut window_applied = false;
                let mut old_visible_count = 0;
                let mut old_axis_count = None;
                if let VideoSeekStripRuntime::Open(session) = &mut self.video_seek_strip_runtime {
                    old_visible_count = session.visible_count;
                    old_axis_count = match &session.axis {
                        VideoSeekStripAxisState::Ready(axis) => Some(axis.cell_count()),
                        VideoSeekStripAxisState::Resolving { .. } => None,
                    };
                    session.presentation = if visible {
                        VideoSeekStripPresentationState::Visible
                    } else {
                        VideoSeekStripPresentationState::Suspended
                    };
                    session.drag_state = VideoSeekStripDragState::Idle;
                    session.visible_pending_since = None;
                    session.visible_pending_reported = false;
                    if let Some(worker) = session.wave_worker.as_ref() {
                        worker.set_background_paused(
                            !visible || wave_background_paused_for_mode(session.center.mode()),
                        );
                    }
                    if visible
                        && let Some(window) = window
                        && window.stamp.session_id == stamp.session_id
                        && window.stamp.generation == stamp.generation
                        && window.stamp.layout_revision == session.layout_revision
                    {
                        if window.center.mode() == session.center.mode() {
                            session.center = window.center;
                        }
                        session.visible_count = window.visible_count.max(1);
                        let raster_size = (window.pixel_width.max(1), window.pixel_height.max(1));
                        if session.wave_raster_size != Some(raster_size) {
                            session.wave_raster_size = Some(raster_size);
                            session.last_wave_request = None;
                            session.pending_wave_span = None;
                        }
                        // Whole-span geometry is committed by the same successful present as
                        // Visible, so rebuild its axis before any redisplay request can use the
                        // fallback count.
                        if session.span == crate::video::seek_strip_layout::SeekStripSpan::Whole {
                            session.rebuild_whole_axis_if_needed();
                            session.pin_whole_center();
                        }
                        window_applied = true;
                    }
                    #[cfg(feature = "test-script")]
                    {
                        session.last_presented_receipt = Some(VideoSeekStripTestScriptReceipt {
                            visible,
                            source_epoch,
                            session_id: stamp.session_id,
                            generation: stamp.generation,
                            layout_revision: window.map(|window| window.stamp.layout_revision),
                            reported_count: window.map(|window| window.visible_count),
                            window_applied,
                        });
                    }
                }
                if visible
                    && let Some(window) = window
                    && !window_applied
                    && let VideoSeekStripRuntime::Open(session) = &self.video_seek_strip_runtime
                {
                    crate::logger::log(format!(
                        "[video-seek-strip] reject presented window: idx={fs_idx} session={} generation={} expected_revision={} reported_revision={} reported_count={}",
                        stamp.session_id.0,
                        stamp.generation,
                        session.layout_revision.0,
                        window.stamp.layout_revision.0,
                        window.visible_count
                    ));
                }
                if visible {
                    self.ensure_visible_video_seek_strip_workers(fs_idx);
                    if let VideoSeekStripRuntime::Open(session) = &mut self.video_seek_strip_runtime
                    {
                        Self::request_video_seek_strip_window(
                            session,
                            if window_applied {
                                StripThumbnailRequestTrigger::WindowRecalculated
                            } else {
                                StripThumbnailRequestTrigger::StripRedisplayed
                            },
                        );
                    }
                    self.sync_native_video_seek_strip(ctx, fs_idx);
                }
                if let VideoSeekStripRuntime::Open(session) = &self.video_seek_strip_runtime {
                    let new_axis_count = match &session.axis {
                        VideoSeekStripAxisState::Ready(axis) => Some(axis.cell_count()),
                        VideoSeekStripAxisState::Resolving { .. } => None,
                    };
                    crate::logger::log(format!(
                        "[video-seek-strip] apply presented update: idx={fs_idx} session={} generation={} revision={} visible={visible} window_applied={window_applied} visible_count={old_visible_count}->{} axis={old_axis_count:?}->{new_axis_count:?} request_id={:?}",
                        stamp.session_id.0,
                        stamp.generation,
                        session.layout_revision.0,
                        session.visible_count,
                        session.last_sent_thumbnail_request_id
                    ));
                }
            }
            crate::video::NativeVideoOutputEvent::ToggleTileMode => {
                let screen = self.video_tile_layout_size(fs_idx, ctx);
                self.toggle_video_tile_mode(fs_idx, screen);
                self.sync_native_video_tile_overlay(ctx, fs_idx);
            }
            crate::video::NativeVideoOutputEvent::TogglePerfOverlay => {
                self.toggle_native_video_perf_overlay(fs_idx);
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::ToggleSidePanelMode => {
                self.cycle_fs_side_panel_mode();
                let label = self.settings.fullscreen_side_panel_mode.label();
                self.show_native_video_overlay_toast(format!("パネル表示: {label}"), false);
                self.sync_native_video_metadata(fs_idx);
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::ToggleBarLock { bar } => {
                let locked = toggle_native_video_bar_lock_setting(&mut self.settings, bar);
                let label = match bar {
                    crate::video::NativeVideoBar::Top => "上部情報バー",
                    crate::video::NativeVideoBar::Seek => "下部シークバー",
                };
                self.settings.save();
                self.sync_native_video_metadata(fs_idx);
                self.show_native_video_overlay_toast(
                    format!("{label}: {}", if locked { "固定" } else { "自動表示" }),
                    false,
                );
                self.mark_native_video_hud_activity(ctx);
                ctx.request_repaint();
            }
            crate::video::NativeVideoOutputEvent::ToggleSeekStripLock {
                generation,
                expected,
            } => {
                if !self.seek_strip_expected_session_is_current(fs_idx, generation, expected) {
                    return None;
                }
                let locked = toggle_native_video_seek_strip_lock_setting(&mut self.settings);
                self.settings.save();
                self.sync_native_video_metadata(fs_idx);
                self.show_native_video_overlay_toast(
                    format!(
                        "シークストリップ: {}",
                        if locked { "固定" } else { "自動表示" }
                    ),
                    false,
                );
                self.mark_native_video_hud_activity(ctx);
                ctx.request_repaint();
            }
            crate::video::NativeVideoOutputEvent::ToggleClickInfoOpen => {
                self.toggle_fullscreen_click_info_open();
                self.sync_native_video_metadata(fs_idx);
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::CloseInfoPanel => {
                crate::ime_focus::record_side_panel_close(ctx, "native_video:explicit_info_close");
                self.close_fullscreen_info_panel();
                self.sync_native_video_metadata(fs_idx);
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::ToggleInfoPanelLock => {
                // 固定は静止画と同じ viewer context 状態。動画側で別に持たない。
                self.fs_info_panel.locked = !self.fs_info_panel.locked;
                if !self.fs_info_panel.locked {
                    self.fs_info_panel.open = crate::ui_helpers::MetadataPanelOpenState::ByPointer;
                }
                self.sync_native_video_metadata(fs_idx);
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::OpenTouchInfoPanel => {
                self.open_fullscreen_touch_info_panel();
                self.sync_native_video_metadata(fs_idx);
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::DismissTouchSidePanels => {
                if self.fs_info_panel.open
                    == crate::ui_helpers::MetadataPanelOpenState::ByTouchHandle
                {
                    self.close_fullscreen_info_panel();
                    self.sync_native_video_metadata(fs_idx);
                }
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::ToggleVst3Gui => {
                if !self.vst3_playback_ui_context_is_main_fullscreen() {
                    self.show_feedback_warning(
                        "VST はメインウィンドウのフルスクリーンでのみ使用できます".to_string(),
                    );
                    self.mark_native_video_hud_activity(ctx);
                    return None;
                }
                let editor_snapshot = self.dsp_bridge.editor_ui_snapshot();
                let editors = crate::video::dsp::read_editor_ui_snapshot(&editor_snapshot);
                if !editors.hwnds.is_empty() {
                    crate::video::native_window::log_vst_button_probe(
                        "toggle-ran",
                        &editors.hwnds,
                        None,
                        self.native_video_presenter_hwnd().unwrap_or(0),
                        self.dsp_bridge.hud_hwnd(),
                        true,
                    );
                }
                self.toggle_native_video_vst3_gui();
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::ToggleAudioMode => {
                // 動画 HUD の「音声モード」ボタン (Inc 7) もキーと同じ toggle owner へ流す。
                // enter 後は native presenter が hidden になるため、このイベントを処理した後は
                // 同バッチの残りが stale になる → poll_video 側で video_audio_mode の遷移を検出して
                // batch を打ち切る。fs_idx / fullscreen 前提の guard は enter 側が正本。
                self.toggle_video_audio_mode(ctx, fs_idx, VideoAudioEnterSource::NativeOutputEvent);
            }
            crate::video::NativeVideoOutputEvent::CloseFullscreen { generation } => {
                if !self.accept_native_video_close(fs_idx, generation, "output_close") {
                    return None;
                }
                return self
                    .handle_fullscreen_close_request_immediate()
                    .detached_close_owner;
            }
            crate::video::NativeVideoOutputEvent::ToggleWindowMode => {
                self.toggle_video_window_mode_for_input(ctx);
            }
            crate::video::NativeVideoOutputEvent::ToggleDisplayMirror => {
                self.toggle_display_mirror(ctx, DisplayMirrorSource::NativeHudMenu);
            }
            crate::video::NativeVideoOutputEvent::ToggleDetachedViewerMode => {
                self.toggle_detached_viewer_mode();
            }
            crate::video::NativeVideoOutputEvent::PlacementReady {
                request_id,
                generation,
                presenter_hwnd,
                host_hwnd,
                requires_retire,
                ..
            } => {
                self.video_presentation_transition.dispatch(
                    super::PresentationTransitionEvent::NativeReady {
                        request_id,
                        candidate: super::PresentationCandidate {
                            presenter_hwnd,
                            native_generation: generation,
                            host_hwnd,
                            requires_retire,
                        },
                    },
                );
                ctx.request_repaint();
            }
            crate::video::NativeVideoOutputEvent::PlacementCommitted {
                request_id,
                generation,
                ..
            } => {
                self.video_presentation_transition.dispatch(
                    super::PresentationTransitionEvent::NativeCommitted {
                        request_id,
                        candidate_generation: generation,
                    },
                );
                ctx.request_repaint();
            }
            crate::video::NativeVideoOutputEvent::PlacementRetired {
                request_id,
                generation,
            } => {
                self.video_presentation_transition.dispatch(
                    super::PresentationTransitionEvent::NativeRetired {
                        request_id,
                        candidate_generation: generation,
                    },
                );
                ctx.request_repaint();
            }
            crate::video::NativeVideoOutputEvent::PlacementAborted { request_id } => {
                self.video_presentation_transition
                    .dispatch(super::PresentationTransitionEvent::NativeAborted { request_id });
                ctx.request_repaint();
            }
            crate::video::NativeVideoOutputEvent::PlacementSwitchFailed { request_id } => {
                self.video_presentation_transition
                    .dispatch(super::PresentationTransitionEvent::NativeFailed { request_id });
                ctx.request_repaint();
            }
            crate::video::NativeVideoOutputEvent::SetVst3PanelVisible { visible } => {
                self.set_native_video_vst3_panel_visible(visible);
                self.sync_native_video_vst3_panel(fs_idx);
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::SetVst3VideoCompact { compact } => {
                self.set_native_video_vst3_compact(compact);
                self.sync_native_video_vst3_panel(fs_idx);
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::SetVst3PanelPos { pos } => {
                self.set_native_video_vst3_panel_pos(pos);
                self.sync_native_video_vst3_panel(fs_idx);
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::Vst3ShowSlotGui { idx, path } => {
                self.show_native_video_vst3_slot_gui(idx, path);
                self.sync_native_video_vst3_panel(fs_idx);
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::Vst3HideSlotGui { idx, path } => {
                self.hide_native_video_vst3_slot_gui(idx, path);
                self.sync_native_video_vst3_panel(fs_idx);
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::Vst3SetBypass { idx, path, bypass } => {
                self.set_native_video_vst3_slot_bypass(idx, path, bypass);
                self.sync_native_video_vst3_panel(fs_idx);
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::Vst3LoadChainSlot { slot_idx } => {
                self.load_vst3_chain_slot(slot_idx);
                self.sync_native_video_vst3_panel(fs_idx);
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::Vst3SaveChainSlot { slot_idx } => {
                self.save_vst3_chain_slot(slot_idx);
                self.sync_native_video_vst3_panel(fs_idx);
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::VideoAdjustLoadSlot { slot_idx } => {
                self.load_video_adjust_slot(slot_idx);
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::VideoAdjustSaveSlot { slot_idx } => {
                self.save_video_adjust_slot(slot_idx);
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::SeekToStartAndPlay => {
                self.handle_native_video_seek_to_start_command(ctx, fs_idx);
            }
            crate::video::NativeVideoOutputEvent::TogglePlay => {
                self.handle_native_video_toggle_play_command(ctx, fs_idx);
            }
            crate::video::NativeVideoOutputEvent::ToggleMute => {
                self.handle_native_video_toggle_mute_command(ctx, fs_idx);
            }
            crate::video::NativeVideoOutputEvent::ToggleLoop => {
                self.handle_native_video_toggle_loop_command(ctx, fs_idx);
            }
            crate::video::NativeVideoOutputEvent::ToggleContinuous => {
                self.cycle_video_continuous_mode_common(ctx, fs_idx);
            }
            crate::video::NativeVideoOutputEvent::SetVolume { volume, persist } => {
                self.handle_native_video_set_volume_command(ctx, fs_idx, volume, persist);
            }
            crate::video::NativeVideoOutputEvent::SetVideoAdjustments {
                mut adjustments,
                persist,
            } => {
                adjustments.sanitize();
                self.settings.video_adjustments = adjustments;
                self.sync_native_video_grade();
                if persist {
                    self.settings.save();
                }
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::RequestVideoScaleSettings {
                filter,
                smoothing_percent,
            } => {
                self.request_native_video_scale_settings(
                    fs_idx,
                    filter,
                    smoothing_percent,
                    crate::video::VideoScaleChangeOrigin::Panel,
                );
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::SetVideoAnime4kBudget { budget } => {
                if self.settings.video_anime4k_budget != budget {
                    self.settings.video_anime4k_budget = budget;
                    self.settings.save();
                }
                if self.settings.video_scale_filter == crate::settings::VideoScaleFilter::Anime {
                    self.request_native_video_scale_settings(
                        fs_idx,
                        self.settings.video_scale_filter,
                        self.settings.video_downscale_smoothing_percent,
                        crate::video::VideoScaleChangeOrigin::Panel,
                    );
                }
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::RemeasureVideoAnime4k => {
                if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                    player.set_native_anime4k_state(
                        self.settings.video_anime4k_budget,
                        crate::video::native_presenter::NativeVideoAnime4kStatus::Measuring {
                            completed: 0,
                            total: crate::video::anime4k_policy::VIDEO_ANIME4K_MEASUREMENT_TOTAL,
                        },
                    );
                    player.start_native_anime4k_measurement();
                }
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::VideoScaleSettingsCommitted {
                filter,
                smoothing_percent,
                anime4k_variant: _,
                toast,
            } => {
                let smoothing_percent =
                    crate::settings::sanitize_downscale_smoothing_percent(smoothing_percent);
                if self.settings.video_scale_filter != filter
                    || self.settings.video_downscale_smoothing_percent != smoothing_percent
                {
                    self.settings.video_scale_filter = filter;
                    self.settings.video_downscale_smoothing_percent = smoothing_percent;
                    self.settings.save();
                }
                if let Some(toast) = toast {
                    self.show_native_video_overlay_warning(toast, false);
                }
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::SetPlaybackSpeed { speed } => {
                self.handle_video_playback_speed_command(ctx, fs_idx, speed);
            }
            crate::video::NativeVideoOutputEvent::CopyFrameToClipboard => {
                self.copy_video_frame_to_clipboard(fs_idx);
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::FrameStep { direction } => {
                self.step_video_frame(ctx, fs_idx, direction);
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::AddBookmarkAt { target_secs } => {
                self.handle_native_video_add_bookmark_command(ctx, fs_idx, Some(target_secs));
            }
            crate::video::NativeVideoOutputEvent::AddBookmarkCurrent => {
                self.handle_native_video_add_bookmark_command(ctx, fs_idx, None);
            }
            crate::video::NativeVideoOutputEvent::SetPinAt { target_secs } => {
                self.handle_native_video_set_pin_command(ctx, fs_idx, target_secs);
            }
            // 動画 HUD 2 段化リデザイン (Phase 4): HUD の前/次マーカーボタンクリック
            // を J/K キーと同じ `jump_native_video_marker` に dispatch する。
            crate::video::NativeVideoOutputEvent::JumpMarker { next } => {
                self.jump_native_video_marker(fs_idx, next);
                self.mark_native_video_hud_activity(ctx);
            }
            // 動画 HUD 2 段化リデザイン (Phase 5): HUD カメラパレットの保存ボタンクリック
            // を Ctrl+S と同じ `save_video_frame_to_file` に dispatch する。
            crate::video::NativeVideoOutputEvent::SaveFrameToFile => {
                self.save_video_frame_to_file(ctx, fs_idx);
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::SetBookmarkTitle { id, title } => {
                self.handle_native_video_set_bookmark_title_command(ctx, fs_idx, id, title);
            }
            crate::video::NativeVideoOutputEvent::DeleteBookmark { id } => {
                self.handle_native_video_delete_bookmark_command(ctx, fs_idx, id);
            }
            crate::video::NativeVideoOutputEvent::DeletePin => {
                self.handle_native_video_delete_pin_command(ctx, fs_idx);
            }
            crate::video::NativeVideoOutputEvent::BulkAddBookmarks { entries } => {
                self.handle_native_video_bulk_add_bookmarks_command(ctx, fs_idx, entries);
            }
            crate::video::NativeVideoOutputEvent::ExportBookmarksToClipboard { seconds_only } => {
                self.handle_native_video_export_bookmarks_command(ctx, fs_idx, seconds_only);
            }
            crate::video::NativeVideoOutputEvent::ClearAllBookmarksForCurrent => {
                self.handle_native_video_clear_all_bookmarks_command(ctx, fs_idx);
            }
            crate::video::NativeVideoOutputEvent::OpenExternalUrl { url } => {
                self.handle_native_video_open_external_url_command(ctx, fs_idx, url);
            }
            crate::video::NativeVideoOutputEvent::SetRating { stars } => {
                if self.set_rating(fs_idx, stars) {
                    self.sync_native_video_metadata(fs_idx);
                }
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::ToggleTag { name } => {
                self.request_tag_toggle_for_selection(&name, crate::app::ActionSurface::Viewer);
                self.sync_native_video_metadata(fs_idx);
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::AddTag { name } => {
                self.request_tag_add_for_selection(&name, crate::app::ActionSurface::Viewer);
                self.sync_native_video_metadata(fs_idx);
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::RemoveTag { name } => {
                self.request_tag_remove_for_selection(&name, crate::app::ActionSurface::Viewer);
                self.sync_native_video_metadata(fs_idx);
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::OpenTagViewForTag { name } => {
                self.open_tag_view_for_tag(&name);
                self.mark_native_video_hud_activity(ctx);
            }
            crate::video::NativeVideoOutputEvent::ToggleNormalize => {
                self.handle_toggle_normalize(ctx, fs_idx);
            }
            crate::video::NativeVideoOutputEvent::DisableNormalize => {
                self.handle_disable_normalize(ctx, fs_idx);
            }
            crate::video::NativeVideoOutputEvent::CancelNormalizeScan => {
                self.handle_cancel_normalize_scan(ctx, fs_idx);
            }
        }
        None
    }

    #[cfg(windows)]
    pub(super) fn handle_native_video_window_event(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        event: crate::video::native_window::NativeVideoWindowEvent,
    ) -> Option<super::DetachedCloseOwner> {
        crate::mouse_seek_debug::log_app_received(&event);
        if self.fullscreen_idx != Some(fs_idx) {
            return None;
        }
        // 音声 VST シェル (Inc 6 ②-3): マウスホイール (動画の前/次ナビ) とマウスボタン
        // (右クリック close / ジェスチャ / タイル) は audio シェルに不適なので無視する。
        // CloseRequested は handle_native_video_output_event が既にシェル離脱へ振っており
        // ここには渡らない。MouseMove/Leave/キーは通す (HUD hover / Esc 離脱)。
        if self
            .music_vst_shell
            .as_ref()
            .is_some_and(|s| s.fs_idx == fs_idx)
            && matches!(
                event,
                crate::video::native_window::NativeVideoWindowEvent::MouseButton(_)
                    | crate::video::native_window::NativeVideoWindowEvent::MouseWheel(_)
            )
        {
            return None;
        }
        let right_drag_owner = self
            .native_video_parked_live_input_window_id
            .map(crate::ring_shortcut::RightDragOwner::DetachedWindow)
            .unwrap_or(crate::ring_shortcut::RightDragOwner::Root);
        match event {
            crate::video::native_window::NativeVideoWindowEvent::CloseRequested { generation } => {
                if !self.accept_native_video_close(fs_idx, generation, "window_close_requested") {
                    return None;
                }
                return self
                    .handle_fullscreen_close_request_immediate()
                    .detached_close_owner;
            }
            crate::video::native_window::NativeVideoWindowEvent::KeyDown(key) => {
                return self.handle_native_video_key_event(ctx, fs_idx, key);
            }
            crate::video::native_window::NativeVideoWindowEvent::KeyUp(key) => {
                if crate::mouse_seek_debug::is_comparison_key(key.virtual_key) {
                    crate::mouse_seek_debug::log_app_key(key.receipt, "release_no_action");
                }
            }
            crate::video::native_window::NativeVideoWindowEvent::Text(_) => {}
            crate::video::native_window::NativeVideoWindowEvent::Ime(_) => {}
            crate::video::native_window::NativeVideoWindowEvent::MouseMove(mouse) => {
                if mouse.x < 340 {
                    self.sync_native_video_timeline_markers(fs_idx);
                }
                if let Some(NativeVideoPointerDown::PanoramaDrag {
                    fs_idx: drag_fs_idx,
                    last_position_points,
                    viewport_height_points,
                    pixels_per_point,
                }) = self.native_video_pointer_down
                {
                    if drag_fs_idx == fs_idx && self.native_video_panorama_input_active(fs_idx) {
                        let current = egui::pos2(
                            mouse.x as f32 / pixels_per_point,
                            mouse.y as f32 / pixels_per_point,
                        );
                        self.apply_native_video_panorama_drag(
                            ctx,
                            fs_idx,
                            current - last_position_points,
                            viewport_height_points,
                        );
                        self.native_video_pointer_down =
                            Some(NativeVideoPointerDown::PanoramaDrag {
                                fs_idx,
                                last_position_points: current,
                                viewport_height_points,
                                pixels_per_point,
                            });
                        self.mark_native_video_hud_activity(ctx);
                        return None;
                    }
                    self.native_video_pointer_down = None;
                }
                if let Some(NativeVideoPointerDown::ZoomPan {
                    fs_idx: drag_fs_idx,
                    last_position_points,
                    region_size_points,
                    pixels_per_point,
                }) = self.native_video_pointer_down
                {
                    if drag_fs_idx == fs_idx && self.native_video_zoom_input_active(fs_idx) {
                        let current = egui::pos2(
                            mouse.x as f32 / pixels_per_point,
                            mouse.y as f32 / pixels_per_point,
                        );
                        self.apply_native_video_zoom_drag(
                            ctx,
                            fs_idx,
                            current - last_position_points,
                            region_size_points,
                        );
                        self.native_video_pointer_down = Some(NativeVideoPointerDown::ZoomPan {
                            fs_idx,
                            last_position_points: current,
                            region_size_points,
                            pixels_per_point,
                        });
                        self.mark_native_video_hud_activity(ctx);
                        return None;
                    }
                    self.native_video_pointer_down = None;
                }
                if self.mouse_ring_flick.is_some() {
                    let result = self.update_native_mouse_ring_flick(
                        ctx,
                        right_drag_owner,
                        crate::ring_shortcut::RingShortcutContext::VideoFullscreen,
                        egui::pos2(mouse.x as f32, mouse.y as f32),
                        true,
                        false,
                    );
                    debug_assert!(result.close_results.detached.len() <= 1);
                    if let Some(owner) = result.close_results.detached.into_iter().next() {
                        return Some(owner);
                    }
                }
                if self.mouse_gesture.is_some() {
                    let result = self.update_native_mouse_gesture(
                        ctx,
                        right_drag_owner,
                        crate::ring_shortcut::RightDragContext::VideoFullscreen,
                        egui::pos2(mouse.x as f32, mouse.y as f32),
                        true,
                        false,
                    );
                    debug_assert!(result.close_results.detached.len() <= 1);
                    if let Some(owner) = result.close_results.detached.into_iter().next() {
                        return Some(owner);
                    }
                }
                // navigation preview の HUD 全画面化で OS が届ける zero-delta (位置不変) move では
                // hud activity を入れない。`mark_native_video_hud_activity` は overlay の位置ゲートを
                // バイパスして `player.mark_cursor_activity()` で auto-hide 済みカーソルを復活させて
                // しまうため、**実際にカーソルが動いた move のときだけ** 呼ぶ (2026-06-06)。位置不変の
                // ときは repaint だけ行う。直近位置不明 (None) の扱いは overlay と同じ純関数
                // `cursor_move_is_activity` に委ねる: hidden 中の None は spurious とみなして抑制し、
                // クリック入場 (= move 未転送) 直後の zero-delta nav でも復活しないようにする。
                let pos = (mouse.x, mouse.y);
                let moved = crate::video::native_presenter::cursor_move_is_activity(
                    self.native_video_last_move_client,
                    pos,
                    self.cursor_hidden(),
                );
                self.native_video_last_move_client = Some(pos);
                if moved {
                    self.mark_native_video_hud_activity(ctx);
                } else {
                    ctx.request_repaint();
                }
            }
            crate::video::native_window::NativeVideoWindowEvent::MouseButton(button) => {
                return self.handle_native_video_mouse_button(ctx, fs_idx, button);
            }
            crate::video::native_window::NativeVideoWindowEvent::MouseWheel(wheel) => {
                self.mark_native_video_hud_activity(ctx);
                if self.normalize_scan_is_modal_for_current_player(fs_idx) {
                    if !wheel.ctrl {
                        let delta = if wheel.delta < 0 { 1 } else { -1 };
                        self.navigate_native_video_fullscreen(ctx, fs_idx, delta);
                    }
                    return None;
                }
                if self.apply_native_video_panorama_wheel(ctx, fs_idx, i32::from(wheel.delta)) {
                    return None;
                }
                if let Some((_, pixels_per_point)) =
                    self.native_video_overlay_geometry_points(fs_idx)
                    && self.apply_native_video_zoom_wheel(
                        ctx,
                        fs_idx,
                        i32::from(wheel.delta),
                        [
                            wheel.x as f32 / pixels_per_point,
                            wheel.y as f32 / pixels_per_point,
                        ],
                    )
                {
                    return None;
                }
                if wheel.ctrl && self.video_tile_mode_active {
                    let delta = if wheel.delta > 0 { -1 } else { 1 };
                    self.adjust_native_video_tile_columns(ctx, fs_idx, delta);
                } else if !wheel.ctrl {
                    let delta = if wheel.delta < 0 { 1 } else { -1 };
                    self.navigate_native_video_fullscreen(ctx, fs_idx, delta);
                }
            }
            crate::video::native_window::NativeVideoWindowEvent::MouseLeave => {
                self.native_video_pointer_down = None;
                self.native_video_context_menu_dismiss_click_started_at = None;
                self.native_video_secondary_press_start = None;
                self.native_video_middle_press_start = None;
                let gesture_was_active = self.mouse_gesture.is_some();
                self.cancel_mouse_ring_flick();
                self.set_native_video_ring_guide_overlay(None);
                if gesture_was_active {
                    self.set_native_video_ring_picker_overlay(None);
                }
                self.request_native_video_hud_repaint(ctx);
            }
            // 内部処理イベント (presenter thread が直接消費する)。UI には届かない想定。
            crate::video::native_window::NativeVideoWindowEvent::GeometryChanged { .. } => {}
            crate::video::native_window::NativeVideoWindowEvent::DpiChanged { .. }
            | crate::video::native_window::NativeVideoWindowEvent::RequestRaiseHud
            | crate::video::native_window::NativeVideoWindowEvent::RequestFocusClaim { .. }
            | crate::video::native_window::NativeVideoWindowEvent::Touch(_)
            | crate::video::native_window::NativeVideoWindowEvent::CursorOwnership(_)
            | crate::video::native_window::NativeVideoWindowEvent::Destroyed => {}
        }
        None
    }

    #[cfg(windows)]
    pub(super) fn handle_native_video_seek_command(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        target_secs: f64,
    ) {
        if self.fullscreen_idx != Some(fs_idx) {
            return;
        }
        let did_seek = if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx)
        {
            player.seek(
                target_secs,
                crate::video::SeekPlayback::PreserveIntent,
                crate::video::SeekOrigin::User,
            );
            self.mark_native_video_hud_activity(ctx);
            true
        } else {
            false
        };
        // CH/BM ループモード時、seek 後に loop_target_secs を再計算する
        // (= 新位置の chapter/bookmark 開始秒に揃える)。
        self.apply_loop_mode_to_player(fs_idx);
        if did_seek {
            self.maybe_start_normalize_scan_for_play_intent(fs_idx);
        }
    }

    #[cfg(windows)]
    pub(crate) fn handle_native_video_tile_seek_command(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        target_secs: f64,
    ) {
        if self.fullscreen_idx != Some(fs_idx) {
            return;
        }
        let did_seek = if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx)
        {
            crate::logger::log(format!(
                "[native-video] tile seek command: idx={fs_idx} target={target_secs:.3} engine_state={} seek_serial={} playing={} pos={:.3} video_rx_len={} audio_rx_len={}",
                player.engine_state_name(),
                player.current_seek_serial(),
                player.is_playing(),
                player.position(),
                player.video_rx_len(),
                player.audio_rx_len()
            ));
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "native_presenter",
                    "tile_seek_command",
                    None,
                    0,
                    &[
                        ("idx", serde_json::Value::from(fs_idx as i64)),
                        ("target", serde_json::Value::from(target_secs)),
                        (
                            "engine_state",
                            serde_json::Value::from(player.engine_state_name()),
                        ),
                        (
                            "seek_serial",
                            serde_json::Value::from(player.current_seek_serial() as i64),
                        ),
                        ("playing", serde_json::Value::from(player.is_playing())),
                        ("position", serde_json::Value::from(player.position())),
                        (
                            "video_rx_len",
                            serde_json::Value::from(player.video_rx_len() as i64),
                        ),
                        (
                            "audio_rx_len",
                            serde_json::Value::from(player.audio_rx_len() as i64),
                        ),
                    ],
                );
            }
            player.seek(
                target_secs,
                crate::video::SeekPlayback::StartPlayback,
                crate::video::SeekOrigin::User,
            );
            player.set_native_tile_overlay(None);
            true
        } else {
            false
        };
        self.close_video_tile_mode();
        self.mark_native_video_hud_activity(ctx);
        self.apply_loop_mode_to_player(fs_idx);
        if did_seek {
            self.maybe_start_normalize_scan_for_play_intent(fs_idx);
        }
    }

    #[cfg(windows)]
    pub(super) fn handle_native_video_seek_to_start_command(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
    ) {
        if self.fullscreen_idx != Some(fs_idx) {
            return;
        }
        let did_seek = if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx)
        {
            // `StartPlayback` の seek は autoplay intent を
            // 立てるので、追加の `toggle_play()` は不要 (Codex P2-1 2026-05-17)。
            // 旧コードは `if !is_playing() { toggle_play() }` で「念のため再生」を
            // 意図していたが、intent ベースの toggle_play (= 2026-05 修正) では
            // `intent_playing()=true` を見て Pause に反転していたバグ。
            player.seek(
                0.0,
                crate::video::SeekPlayback::StartPlayback,
                crate::video::SeekOrigin::User,
            );
            true
        } else {
            false
        };
        if did_seek {
            self.mark_native_video_hud_activity(ctx);
            // 0 への seek は loop_target も chapter/bookmark の最初の区間に揃える
            self.apply_loop_mode_to_player(fs_idx);
            self.maybe_start_normalize_scan_for_play_intent(fs_idx);
        }
    }

    #[cfg(windows)]
    pub(super) fn handle_native_video_toggle_play_command(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
    ) {
        if self.fullscreen_idx != Some(fs_idx) {
            return;
        }
        let will_request_play = match self.fs_cache.get(&fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => !player.intent_playing(),
            _ => false,
        };
        if will_request_play {
            if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                player.register_playback_start(crate::video::PlaybackStartOrigin::UserPlay);
            }
        }
        if will_request_play && self.start_normalize_scan_for_deferred_play_intent(fs_idx) {
            self.mark_native_video_hud_activity(ctx);
            return;
        }
        let modal_scan_this_video = self.normalize_scan_is_modal_for_current_player(fs_idx);
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            player.toggle_play();
            if will_request_play && player.audio_preroll_suspended() && !modal_scan_this_video {
                crate::logger::log(format!(
                    "[native-video] resume playback after deferred normalize scan was unavailable idx={fs_idx}"
                ));
                player.set_audio_preroll_suspended(false);
            }
            self.mark_native_video_hud_activity(ctx);
            self.maybe_start_normalize_scan_for_play_intent(fs_idx);
        }
    }

    #[cfg(windows)]
    pub(super) fn handle_native_video_open_external_url_command(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        url: String,
    ) {
        if self.fullscreen_idx != Some(fs_idx) {
            return;
        }
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            player.set_playing_with_origin(false, crate::video::PlaybackStartOrigin::UserPlay);
        }
        crate::ui_helpers::open_url(&url);
        self.mark_native_video_hud_activity(ctx);
    }

    #[cfg(windows)]
    pub(super) fn handle_native_video_toggle_mute_command(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
    ) {
        if self.fullscreen_idx != Some(fs_idx) {
            return;
        }
        if self.toggle_video_session_mute_for_fs_idx(fs_idx) {
            self.mark_native_video_hud_activity(ctx);
        }
    }

    #[cfg(windows)]
    pub(super) fn handle_native_video_toggle_loop_command(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
    ) {
        if self.fullscreen_idx != Some(fs_idx) {
            return;
        }
        self.cycle_native_video_loop_common(ctx, fs_idx);
    }

    /// L キー / ループボタンクリックのサイクル処理 (cfg 不問の共通部)。
    /// CH/BM 段階は当該動画にデータが無いとき自動でスキップする。
    /// 設定保存 → effective mode を再計算して player に反映 → トースト → HUD activity 更新。
    pub(crate) fn cycle_native_video_loop_common(&mut self, ctx: &egui::Context, fs_idx: usize) {
        if self.video_continuous_mode.is_enabled() {
            self.show_native_video_overlay_warning("連続再生中はループ無効".to_string(), false);
            self.mark_native_video_hud_activity(ctx);
            return;
        }
        // Phase 1: チャプター / ブックマークの有無を取得 (player から snapshot)
        let (path, has_ch) = match self.fs_cache.get(&fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => {
                let chapters_empty = player.info().map(|i| i.chapters.is_empty()).unwrap_or(true);
                (player.path().clone(), !chapters_empty)
            }
            _ => return,
        };
        // Phase 2: bookmark cache を ensure してから snapshot 経由で取得
        self.ensure_fullscreen_video_marker_cache(fs_idx);
        let (_pin, bookmarks) = self.fullscreen_video_marker_snapshot(fs_idx, &path);
        let has_bm = !bookmarks.is_empty();

        let next = crate::settings::cycle_loop_mode(self.settings.video_loop_mode, has_ch, has_bm);
        self.settings.video_loop_mode = next;
        // 旧 bool を in-memory でも同期 (= save() 内 clone でも導出するが念のため)。
        self.settings.video_loop = !matches!(next, crate::settings::VideoLoopMode::Off);
        self.settings.save();

        self.apply_loop_mode_to_player(fs_idx);

        // トースト通知 (右上、J/K や画像系ショートカットと同じ位置・サイズ)。
        // 中央 (= centered=true) はクリック面積が大きすぎてループボタンを覆ってしまう。
        let label = next.label();
        self.show_native_video_overlay_toast(format!("ループ: {label}"), false);

        #[cfg(windows)]
        self.mark_native_video_hud_activity(ctx);
        #[cfg(not(windows))]
        let _ = ctx;
    }

    /// 現在の `settings.video_loop_mode` と動画の chapter/bookmark 状況から
    /// `effective_mode` を計算し、player に loop_enabled / loop_target_secs / display_mode を
    /// 反映する。
    ///
    /// 呼ぶ場所: 動画 open 直後、VideoInfo 到着、L キー / ボタンクリック (cycle 経由)、
    /// 各種 seek 後 (J/K, ←/→, シークバー, タイル seek, マーカージャンプ),
    /// ブックマーク CRUD 直後, ナビゲーション後。
    pub(crate) fn apply_loop_mode_to_player(&mut self, fs_idx: usize) {
        if self.video_continuous_mode.is_enabled() {
            if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                player.set_loop_enabled(false);
                player.set_native_loop_enabled(false);
                player.set_native_loop_mode(self.settings.video_loop_mode);
                player.set_native_continuous_mode(self.video_continuous_mode);
            }
            return;
        }
        // Phase 1: player から必要データを snapshot して borrow を即解放
        let (path, chapter_starts, seek_base, pos, serial) = {
            let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) else {
                return;
            };
            let chapters = player.info().map(|i| i.chapters.as_slice()).unwrap_or(&[]);
            (
                player.path().clone(),
                crate::video::decoder::boundary_starts_from_chapters(chapters),
                player.user_seek_base_secs(),
                player.position_secs(),
                player.current_seek_serial(),
            )
        };

        // Phase 2: cache 経由で bookmark を取得 (fallback DB 読みを許容、cycle 1 回限り)
        let (_pin, bookmarks) = self.fullscreen_video_marker_snapshot(fs_idx, &path);
        let bookmark_starts = crate::video_bookmarks::boundary_starts_from_bookmarks(&bookmarks);
        let has_ch = !chapter_starts.is_empty();
        let has_bm = !bookmark_starts.is_empty();
        let display_mode = self.settings.video_loop_mode;
        let eff = crate::settings::effective_loop_mode(display_mode, has_ch, has_bm);

        let target = match eff {
            crate::settings::VideoLoopMode::Off | crate::settings::VideoLoopMode::Full => 0.0,
            crate::settings::VideoLoopMode::Chapter => {
                crate::settings::start_at(&chapter_starts, seek_base).unwrap_or(0.0)
            }
            crate::settings::VideoLoopMode::Bookmark => {
                crate::settings::start_at(&bookmark_starts, seek_base).unwrap_or(0.0)
            }
        };
        let enabled = !matches!(eff, crate::settings::VideoLoopMode::Off);

        // Phase 3: 再度 player を借りて状態を push
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            player.set_loop_enabled(enabled);
            player.set_loop_target_secs(target);
            #[cfg(windows)]
            player.set_native_loop_mode(display_mode); // HUD 表示は user intent
            #[cfg(windows)]
            player.set_native_loop_enabled(enabled); // 互換のため残す
            player.set_native_continuous_mode(self.video_continuous_mode);
        }
        self.last_loop_pos.insert(fs_idx, (pos, serial));
    }

    /// 動画再生中、CH/BM ループモード時に「次境界跨ぎ」を検出してループ seek を発行する。
    /// `poll_video` の Phase 3 (= native_events 反映後) から fs_idx ごとに呼ぶ。
    ///
    /// 手動 seek (シークバー/J/K/←/→/タイル) は serial 変化で検出して baseline 更新のみに
    /// 切り替え、誤爆 seek を防ぐ (Codex P1 第2ラウンド)。
    pub(crate) fn tick_native_video_loop_boundary(
        &mut self,
        fs_idx: usize,
    ) -> Option<std::time::Duration> {
        if self.video_continuous_mode.is_enabled() {
            return None;
        }
        let display_mode = self.settings.video_loop_mode;
        // 早期 return: HUD 表示は CH/BM でも、effective が Off/Full なら何もしない
        // (= データ無し動画では境界 tick が発火しない)。
        if matches!(
            display_mode,
            crate::settings::VideoLoopMode::Off | crate::settings::VideoLoopMode::Full
        ) {
            return None;
        }
        // Phase 1: player + cache から必要データを snapshot。再生中でなければ何もしない。
        // 一時停止 / scrub 中は baseline だけ最新位置に更新 (Codex P2 第7ラウンド —
        // 一時停止中に境界手前へ scrub すると即ループ開始点へ戻されるのを防ぐ)。
        let (cur, serial, chapters_owned, is_playing, speed) = {
            let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) else {
                return None;
            };
            let chapters = player
                .info()
                .map(|i| i.chapters.clone())
                .unwrap_or_default();
            (
                player.position_secs(),
                player.current_seek_serial(),
                chapters,
                player.is_playing(),
                player.playback_speed(),
            )
        };
        if !is_playing {
            self.last_loop_pos.insert(fs_idx, (cur, serial));
            return None;
        }

        // bookmarks は cache 直読み (DB fallback しない)
        let bookmarks = match self
            .fullscreen_video_marker_cache
            .as_ref()
            .filter(|c| c.fs_idx == fs_idx)
        {
            Some(c) => c.bookmarks.clone(),
            None => return None,
        };

        let chapter_starts = crate::video::decoder::boundary_starts_from_chapters(&chapters_owned);
        let bookmark_starts = crate::video_bookmarks::boundary_starts_from_bookmarks(&bookmarks);
        let has_ch = !chapter_starts.is_empty();
        let has_bm = !bookmark_starts.is_empty();
        let eff = crate::settings::effective_loop_mode(display_mode, has_ch, has_bm);
        if !matches!(
            eff,
            crate::settings::VideoLoopMode::Chapter | crate::settings::VideoLoopMode::Bookmark
        ) {
            return None;
        }
        let starts = match eff {
            crate::settings::VideoLoopMode::Chapter => chapter_starts,
            crate::settings::VideoLoopMode::Bookmark => bookmark_starts,
            _ => unreachable!(),
        };
        if starts.is_empty() {
            return None;
        }

        let (prev_pos, prev_serial) = self
            .last_loop_pos
            .get(&fs_idx)
            .copied()
            .unwrap_or((cur, serial));

        // 境界判定: prev_pos 側の区間で計算 (Codex P1 — cur 側は跨いだ瞬間に次区間に入る)
        let prev_start = crate::settings::start_at(&starts, prev_pos).unwrap_or(0.0);
        let next_boundary = crate::settings::first_boundary_after(&starts, prev_start);

        const LOOP_BOUNDARY_TOL: f64 = 0.020;
        let schedule_from = match crate::settings::decide_boundary_action(
            prev_pos,
            prev_serial,
            cur,
            serial,
            prev_start,
            next_boundary,
            LOOP_BOUNDARY_TOL,
        ) {
            crate::settings::BoundaryDecision::BaselineUpdate => {
                // serial 変化 / 巻き戻り → loop_target_secs を cur 基準で再計算 + baseline 更新
                let new_target = crate::settings::start_at(&starts, cur).unwrap_or(0.0);
                if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                    player.set_loop_target_secs(new_target);
                }
                self.last_loop_pos.insert(fs_idx, (cur, serial));
                cur
            }
            crate::settings::BoundaryDecision::Loop { seek_to } => {
                if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                    player.seek(
                        seek_to,
                        crate::video::SeekPlayback::StartPlayback,
                        crate::video::SeekOrigin::Internal(
                            crate::video::InternalContinuation::Loop,
                        ),
                    );
                    // loop_target は同区間の開始 (= seek_to) で維持
                    player.set_loop_target_secs(seek_to);
                }
                // seek 後 baseline は seek_to に。次 tick で serial 変化を検出すれば baseline
                // が再更新される。
                self.last_loop_pos.insert(fs_idx, (seek_to, serial));
                seek_to
            }
            crate::settings::BoundaryDecision::Continue => {
                // 現区間の開始秒 (= prev_start) で loop_target を維持する。
                // これで動画 open 直後 (info() 未到着 → 初期 0.0) から info() 到着後の最初の
                // tick で正しい値に書き換わる。値が変わらない通常 tick では no-op。
                if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                    player.set_loop_target_secs(prev_start);
                }
                self.last_loop_pos.insert(fs_idx, (cur, serial));
                cur
            }
        };
        let schedule_start = crate::settings::start_at(&starts, schedule_from).unwrap_or(0.0);
        crate::settings::first_boundary_after(&starts, schedule_start)
            .and_then(|boundary| playback_position_deadline(schedule_from, boundary, speed))
    }

    /// 音量ノーマライズ ボタン左クリック (3 状態モデル: Off → ON 化 / OnApplied → OFF 化 /
    /// OnUnmeasured → スキャン起動)。
    #[cfg(windows)]
    pub(crate) fn handle_toggle_normalize(&mut self, ctx: &egui::Context, fs_idx: usize) {
        if self.fullscreen_idx != Some(fs_idx) {
            return;
        }
        // [Scanning] のモーダル段階だけクリック無効。仮 gain 適用後のバックグラウンド
        // scan 中は、クリック OFF で scan cancel + 全体 OFF にできる。
        if self.normalize_state.as_ref().is_some_and(|state| {
            state.owner_context_id == self.projected_viewer_context_id()
                && !state.provisional_applied
        }) {
            return;
        }
        use crate::video::normalize_types::NormalizeUiState;
        // ── snapshot phase: self の借用を短くする ──
        let current_state = self.normalize_ui_state_for_player(fs_idx);
        let target_milli = self.settings.clamped_audio_normalize_target_lufs_milli();
        let current_path: Option<PathBuf> = match self.fs_cache.get(&fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => Some(player.path().to_path_buf()),
            _ => None,
        };
        let Some(current_path) = current_path else {
            return;
        };

        match current_state {
            NormalizeUiState::OnApplied { .. } | NormalizeUiState::ProvisionalApplied { .. } => {
                // [OnApplied/ProvisionalApplied] → [Off]:
                // グローバル OFF + 全 player に gain=1.0 適用。仮 scan 中なら cancel も行う。
                self.disable_normalize_globally();
            }
            NormalizeUiState::OnUnmeasured => {
                // [OnUnmeasured] → [Scanning]: グローバル ON は維持、スキャン起動
                self.start_normalize_scan(fs_idx);
            }
            NormalizeUiState::Off => {
                // [Off] → [OnApplied] or [Scanning]: グローバル ON 化、現在動画 DB lookup
                self.settings.audio_normalize_enabled = true;
                self.settings.save();
                if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                    player.reset_normalize_gains(true);
                }
                let lookup = self.audio_normalize_db.as_ref().and_then(|db| {
                    let FsCacheEntry::Video { player, .. } = self.fs_cache.get(&fs_idx)? else {
                        return None;
                    };
                    let info = player.info()?;
                    db.lookup(
                        &current_path,
                        target_milli,
                        player.applied_audio_stream_index()?,
                        info.default_audio_stream_index,
                    )
                });
                if let Some(result) = lookup {
                    self.apply_normalize_gain_db_to_player(fs_idx, result.gain_db);
                    self.set_normalize_ui_state_for_player(
                        fs_idx,
                        NormalizeUiState::OnApplied {
                            gain_db: result.gain_db,
                        },
                    );
                } else {
                    self.start_normalize_scan(fs_idx);
                }
                self.start_normalize_lookups_for_selected_tracks(fs_idx);
                // Every viewer owns its own player tables. Resolve the other
                // players through their owner's async lookup route.
                let current_context = self.projected_viewer_context_id();
                self.start_normalize_lookups_in_mounted_context_except(Some(fs_idx));
                for context_id in self.viewer_context_ids() {
                    if context_id != current_context {
                        self.with_viewer_context(context_id, |context| {
                            context.start_normalize_lookups_in_mounted_context_except(None);
                        })
                        .expect("live viewer context must mount for global Norm ON");
                    }
                }
            }
            NormalizeUiState::Scanning => {
                // is_some() ガードで通常到達しない
            }
        }
        self.mark_native_video_hud_activity(ctx);
    }

    /// 音量ノーマライズ ボタン右クリック (どの状態からでもグローバル OFF 化、救済経路)。
    #[cfg(windows)]
    pub(crate) fn handle_disable_normalize(&mut self, ctx: &egui::Context, fs_idx: usize) {
        if self.fullscreen_idx != Some(fs_idx) {
            return;
        }
        self.disable_normalize_globally();
        self.mark_native_video_hud_activity(ctx);
    }

    /// 進捗パネル × ボタン or ESC でキャンセル。
    /// take() で state を捨てて新規スキャン即開始可能にする。
    #[cfg(windows)]
    pub(crate) fn handle_cancel_normalize_scan(&mut self, ctx: &egui::Context, fs_idx: usize) {
        self.cancel_normalize_scan(ctx, fs_idx, "user_cancelled");
    }

    #[cfg(windows)]
    fn cancel_normalize_scan(&mut self, ctx: &egui::Context, fs_idx: usize, reason: &'static str) {
        let should_drop = self
            .normalize_state
            .as_ref()
            .map(|s| s.owner_context_id == self.projected_viewer_context_id() && s.fs_idx == fs_idx)
            .unwrap_or(false);
        if !should_drop {
            return;
        }
        if let Some(state) = self.normalize_state.take() {
            state.cancel();
            self.emit_normalize_scan_diagnostic(
                state.fs_idx,
                &state.file_path,
                "normalize_scan_terminal",
                reason,
                state.provisional_result.map(|result| result.gain_db),
            );
            self.normalize_auto_scan_suppressed.insert(
                crate::app::normalize::NormalizeTargetKey::new(
                    state.fs_idx,
                    state.file_path.clone(),
                    state.stream_index,
                ),
            );
            // 元再生状態に復帰
            if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&state.fs_idx) {
                player.set_normalize_gain_for_stream(state.stream_index, 1.0);
                if state.was_playing
                    && player.applied_audio_stream_index() == Some(state.stream_index)
                {
                    player
                        .set_playing_internal(true, crate::video::InternalContinuation::Normalize);
                    player.set_audio_preroll_suspended(false);
                }
            }
            self.normalize_ui_states.insert(
                crate::app::normalize::NormalizeTargetKey::new(
                    state.fs_idx,
                    state.file_path,
                    state.stream_index,
                ),
                crate::video::normalize_types::NormalizeUiState::OnUnmeasured,
            );
            // worker は cancel atomic を見て早期 return、_join + rx も drop で解放される
        }
        self.mark_native_video_hud_activity(ctx);
    }

    /// 全 viewer context の VideoPlayer に gain=1.0 を即時適用 + Settings 保存。
    /// DB エントリは残す (= 次回 ON 復帰で即適用できる)。
    #[cfg(windows)]
    pub(super) fn disable_normalize_globally(&mut self) {
        if let Some(state) = self.normalize_state.take() {
            state.cancel();
            self.emit_normalize_scan_diagnostic(
                state.fs_idx,
                &state.file_path,
                "normalize_scan_terminal",
                "normalize_disabled",
                state.provisional_result.map(|result| result.gain_db),
            );
            self.resume_cancelled_normalize_scan_owner(&state);
        }
        self.settings.audio_normalize_enabled = false;
        self.settings.save();
        self.disable_normalize_in_mounted_context();
        let current_context = self.projected_viewer_context_id();
        for context_id in self.viewer_context_ids() {
            if context_id != current_context {
                self.with_viewer_context(context_id, |context| {
                    context.disable_normalize_in_mounted_context();
                })
                .expect("live viewer context must mount for global Norm OFF");
            }
        }
    }

    #[cfg(windows)]
    fn disable_normalize_in_mounted_context(&mut self) {
        use crate::video::normalize_types::NormalizeUiState;
        self.normalize_auto_scan_suppressed.clear();
        self.normalize_ui_states.clear();
        let fs_idxs: Vec<usize> = self.fs_cache.keys().copied().collect();
        for idx in fs_idxs {
            if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&idx) {
                player.reset_normalize_gains(false);
                if let Some(stream) = player.applied_audio_stream_index() {
                    apply_normalize_gain_with_perf(player, idx, stream, 1.0, 0.0, "toggle_off");
                }
                self.set_normalize_ui_state_for_player(idx, NormalizeUiState::Off);
            }
        }
    }

    #[cfg(windows)]
    fn resume_cancelled_normalize_scan_owner(
        &mut self,
        state: &crate::app::normalize::NormalizeScanState,
    ) {
        let resume = |owner: &mut Self| {
            if let Some(FsCacheEntry::Video { player, .. }) = owner.fs_cache.get(&state.fs_idx) {
                if player.path() == state.file_path.as_path() {
                    if state.was_playing {
                        player.set_playing_internal(
                            true,
                            crate::video::InternalContinuation::Normalize,
                        );
                    }
                    player.set_audio_preroll_suspended(false);
                    owner.normalize_ui_states.insert(
                        crate::app::normalize::NormalizeTargetKey::new(
                            state.fs_idx,
                            state.file_path.clone(),
                            state.stream_index,
                        ),
                        crate::video::normalize_types::NormalizeUiState::OnUnmeasured,
                    );
                }
            }
        };
        if state.owner_context_id == self.projected_viewer_context_id() {
            resume(self);
        } else if matches!(
            self.viewer_context_residence(state.owner_context_id),
            crate::app::viewer_context_registry::ContextResidence::AtRest
        ) {
            self.with_viewer_context(state.owner_context_id, resume)
                .expect("scan owner must mount to release preroll");
        }
    }

    /// 1 player に gain_db を線形変換して適用。
    /// **audio buffer は clear しない** (= `apply_normalize_gain_with_perf` の doc 参照)。
    /// 過去に `clear_audio_output_buffer()` を併用していたが、`raw_pending` 5 秒分を
    /// 捨てて A/V offset が永続的にズレるバグの原因だったので 2026-05-11 に削除。
    #[cfg(windows)]
    pub(super) fn apply_normalize_gain_db_to_player(&mut self, fs_idx: usize, gain_db: f32) {
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            let linear = 10.0_f64.powf(gain_db as f64 / 20.0);
            if let Some(stream) = player.applied_audio_stream_index() {
                apply_normalize_gain_with_perf(
                    player,
                    fs_idx,
                    stream,
                    linear,
                    gain_db,
                    "toggle_on",
                );
            }
        }
    }

    /// Other players enter a new table epoch and resolve in their viewer context.
    #[cfg(windows)]
    fn start_normalize_lookups_in_mounted_context_except(&mut self, except_fs_idx: Option<usize>) {
        self.normalize_auto_scan_suppressed.clear();
        self.normalize_ui_states
            .retain(|key, _| Some(key.fs_idx) == except_fs_idx);
        let other_idxs: Vec<usize> = self
            .fs_cache
            .iter()
            .filter_map(|(idx, entry)| match entry {
                FsCacheEntry::Video { .. } if Some(*idx) != except_fs_idx => Some(*idx),
                _ => None,
            })
            .collect();
        for idx in other_idxs {
            if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&idx) {
                player.reset_normalize_gains(true);
            }
            self.start_normalize_lookups_for_selected_tracks(idx);
        }
    }

    /// ノーマライズ ON + 未測定 + 再生 intent が立っている動画だけ、自動スキャンを開始する。
    ///
    /// 再生中の seek / play toggle / open 直後など複数経路から呼ぶため、ここで冪等性を
    /// 一元的に守る。ユーザーキャンセルやスキャン失敗後は、この fullscreen セッション中の
    /// 自動再発火を抑止し、手動 Norm クリックだけで再試行できるようにする。
    #[cfg(windows)]
    pub(super) fn maybe_start_normalize_scan_for_play_intent(&mut self, fs_idx: usize) -> bool {
        let should_scan = match self.fs_cache.get(&fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => player.intent_playing(),
            _ => false,
        };
        if !should_scan {
            return false;
        }
        self.start_normalize_scan_for_deferred_play_intent(fs_idx)
    }

    /// 未測定動画をこれから再生する場合に、再生開始前の一瞬の未補正音を避けるため
    /// player は paused intent + audio preroll suspended のまま scan を開始し、
    /// 完了後に再生 intent と preroll を復帰する。
    #[cfg(windows)]
    pub(super) fn start_normalize_scan_for_deferred_play_intent(&mut self, fs_idx: usize) -> bool {
        if self.mark_existing_normalize_scan_for_deferred_play(fs_idx) {
            return true;
        }
        if !self.normalize_auto_scan_target_ready(fs_idx) {
            return false;
        }
        self.start_normalize_scan_inner(fs_idx, Some(true));
        true
    }

    /// 再生前スキャンを開始できなかった場合の保険。
    ///
    /// 旧動画の scan がまだ残っているなどの理由で guard に弾かれても、player を
    /// audio_preroll_suspended のままにすると再生・seek が進まなくなる。未補正で
    /// 再生を始められる状態に戻し、次の機会の自動 scan に任せる。
    #[cfg(windows)]
    pub(super) fn resume_deferred_normalize_playback_without_scan(&mut self, fs_idx: usize) {
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            if player.audio_preroll_suspended() {
                crate::logger::log(format!(
                    "[native-video] deferred normalize scan not started; resume playback idx={fs_idx}"
                ));
            }
            player.set_playing_internal(true, crate::video::InternalContinuation::Normalize);
            player.set_audio_preroll_suspended(false);
        }
    }

    #[cfg(windows)]
    pub(super) fn normalize_auto_scan_target_ready(&self, fs_idx: usize) -> bool {
        if !self.normalize_auto_scan_policy_ready(fs_idx) {
            return false;
        }
        let Some(key) = self.normalize_key_for_player(fs_idx) else {
            return false;
        };
        matches!(self.fs_cache.get(&fs_idx),
            Some(FsCacheEntry::Video { player, .. }) if matches!(
                player.normalize_track_gain(key.stream_index),
                crate::video::normalize_gain::NormalizeTrackGain::Gain(_)))
    }

    #[cfg(windows)]
    fn normalize_auto_scan_policy_ready(&self, fs_idx: usize) -> bool {
        use crate::video::normalize_types::NormalizeUiState;
        let Some(key) = self.normalize_key_for_player(fs_idx) else {
            return false;
        };
        self.settings.audio_normalize_enabled
            && self.fullscreen_idx == Some(fs_idx)
            && !self.normalize_auto_scan_suppressed.contains(&key)
            && self.normalize_ui_states.get(&key).copied() == Some(NormalizeUiState::OnUnmeasured)
            && matches!(self.fs_cache.get(&fs_idx), Some(FsCacheEntry::Video { player, .. })
                if player.audio_track_selection().is_none_or(|selection|
                    selection.desired == selection.applied
                        && selection.applied.stream_index == key.stream_index
                        && selection.display_state(false)
                            == crate::video::AudioTrackSelectionDisplayState::Applied))
    }

    #[cfg(windows)]
    fn normalize_scan_matches_current_player(&self, fs_idx: usize) -> bool {
        let Some(state) = self.normalize_state.as_ref() else {
            return false;
        };
        if state.owner_context_id != self.projected_viewer_context_id() || state.fs_idx != fs_idx {
            return false;
        }
        match self.fs_cache.get(&fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => {
                player.path() == state.file_path.as_path()
                    && player.applied_audio_stream_index() == Some(state.stream_index)
            }
            _ => false,
        }
    }

    #[cfg(windows)]
    /// 仮 gain 適用前の scan は、未補正音の先読みを避けるため再生・キー操作を
    /// モーダルに止める。`ProvisionalApplied` 後は同じ worker が走っていても
    /// 確定値待ちのバックグラウンド scan なので通常操作を許可する。
    pub(crate) fn normalize_scan_is_modal_for_current_player(&self, fs_idx: usize) -> bool {
        self.normalize_scan_matches_current_player(fs_idx)
            && self
                .normalize_state
                .as_ref()
                .is_some_and(|state| !state.provisional_applied)
    }

    #[cfg(windows)]
    fn mark_existing_normalize_scan_for_deferred_play(&mut self, fs_idx: usize) -> bool {
        if !self.normalize_scan_is_modal_for_current_player(fs_idx) {
            return false;
        }
        if let Some(state) = self.normalize_state.as_mut() {
            state.was_playing = true;
        }
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            player.set_audio_preroll_suspended(true);
            player.set_playing_internal(false, crate::video::InternalContinuation::Normalize);
        }
        true
    }

    /// スキャン worker thread を起動。再生中なら一時停止 → スキャン → poll で完了検知。
    #[cfg(windows)]
    pub(super) fn start_normalize_scan(&mut self, fs_idx: usize) {
        self.start_normalize_scan_inner(fs_idx, None);
    }

    #[cfg(windows)]
    fn start_normalize_scan_inner(&mut self, fs_idx: usize, was_playing_override: Option<bool>) {
        use crate::video::normalize_types::NormalizeUiState;
        let (path, stream_index, was_playing, ui_wake) = match self.fs_cache.get(&fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => {
                let Some(stream_index) = player.applied_audio_stream_index() else {
                    return;
                };
                let was_playing = was_playing_override.unwrap_or_else(|| player.intent_playing());
                (
                    player.path().to_path_buf(),
                    stream_index,
                    was_playing,
                    player.ui_wake_handle(),
                )
            }
            _ => return,
        };
        let key =
            crate::app::normalize::NormalizeTargetKey::new(fs_idx, path.clone(), stream_index);
        self.normalize_auto_scan_suppressed.remove(&key);
        // 既存 state を捨てる (cancel を立てておく) — 通常は is_some() で弾かれているが defensive
        if let Some(prev) = self.normalize_state.take() {
            prev.cancel();
            self.resume_cancelled_normalize_scan_owner(&prev);
            self.emit_normalize_scan_diagnostic(
                prev.fs_idx,
                &prev.file_path,
                "normalize_scan_terminal",
                "superseded",
                prev.provisional_result.map(|result| result.gain_db),
            );
        }
        // 再生中なら一時停止し、測定前の raw→processed 先読みも止める。
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            if was_playing {
                player.set_audio_preroll_suspended(true);
                player.set_playing_internal(false, crate::video::InternalContinuation::Normalize);
            }
            // A manual scan can supersede an in-flight lookup. Invalidate its exact request
            // after suspension so a late cache result cannot replace this scan's gain.
            player.set_normalize_gain_for_stream(stream_index, 1.0);
        }
        let target_milli = self.settings.clamped_audio_normalize_target_lufs_milli();
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(crate::video::normalize_scanner::NormalizeScanProgress::default());
        let (tx, rx) = mpsc::channel();
        let cancel_clone = cancel.clone();
        let progress_clone = progress.clone();
        let path_clone = path.clone();
        let provisional_ui_wake = Arc::clone(&ui_wake);
        let join = std::thread::Builder::new()
            .name("normalize-scan".to_string())
            .spawn(move || {
                let tx_provisional = tx.clone();
                let mut send_provisional =
                    move |result: crate::video::normalize_types::NormalizeResult| {
                        send_normalize_message_with_wake(
                            &tx_provisional,
                            &provisional_ui_wake,
                            crate::app::normalize::NormalizeMessage::Provisional(result),
                        );
                    };
                let result = crate::video::normalize_scanner::scan_audio_loudness_with_provisional(
                    &path_clone,
                    stream_index,
                    target_milli,
                    cancel_clone,
                    progress_clone,
                    crate::video::normalize_scanner::PROVISIONAL_SCAN_AFTER_SECS,
                    &mut send_provisional,
                );
                send_normalize_message_with_wake(
                    &tx,
                    &ui_wake,
                    crate::app::normalize::NormalizeMessage::from(result),
                );
            });
        let join = match join {
            Ok(j) => j,
            Err(e) => {
                crate::logger::log(format!("normalize-scan thread spawn failed: {e}"));
                self.emit_normalize_scan_diagnostic(
                    fs_idx,
                    &path,
                    "normalize_scan_terminal",
                    "spawn_error",
                    None,
                );
                // Codex P2: spawn 失敗時は元再生状態に戻し、UI 状態も OnUnmeasured に
                if was_playing {
                    if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                        player.set_normalize_gain_for_stream(stream_index, 1.0);
                        player.set_playing_internal(
                            true,
                            crate::video::InternalContinuation::Normalize,
                        );
                        player.set_audio_preroll_suspended(false);
                    }
                }
                if !was_playing {
                    if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                        player.set_normalize_gain_for_stream(stream_index, 1.0);
                    }
                }
                self.normalize_ui_states
                    .insert(key.clone(), NormalizeUiState::OnUnmeasured);
                self.normalize_auto_scan_suppressed.insert(key);
                return;
            }
        };
        self.emit_normalize_scan_diagnostic(fs_idx, &path, "normalize_scan_start", "running", None);
        self.normalize_state = Some(crate::app::normalize::NormalizeScanState {
            owner_context_id: self.projected_viewer_context_id(),
            fs_idx,
            stream_index,
            cancel,
            progress,
            rx,
            was_playing,
            file_path: path,
            target_lufs_milli: target_milli,
            provisional_applied: false,
            provisional_result: None,
            _join: join,
        });
        self.normalize_ui_states
            .insert(key, NormalizeUiState::Scanning);
    }

    /// スキャン完了 / キャンセル / エラーを検知して後処理する。`App::update` から毎フレーム呼ぶ。
    #[cfg(windows)]
    pub(super) fn poll_normalize_scan(&mut self, _ctx: &egui::Context) {
        use crate::video::normalize_types::NormalizeUiState;
        if self
            .normalize_state
            .as_ref()
            .is_some_and(|state| state.owner_context_id != self.projected_viewer_context_id())
        {
            return;
        }
        // 1. メッセージ peek (try_recv)
        let msg = match self.normalize_state.as_ref() {
            Some(state) => match state.rx.try_recv() {
                Ok(msg) => Some(Ok(msg)),
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => Some(Err(())),
            },
            None => return,
        };
        if let Some(Ok(crate::app::normalize::NormalizeMessage::Provisional(result))) = msg {
            let Some((fs_idx, file_path, stream_index, was_playing)) =
                self.normalize_state.as_ref().map(|state| {
                    (
                        state.fs_idx,
                        state.file_path.clone(),
                        state.stream_index,
                        state.was_playing,
                    )
                })
            else {
                return;
            };
            let still_valid = match self.fs_cache.get(&fs_idx) {
                Some(FsCacheEntry::Video { player, .. }) => player.path() == file_path.as_path(),
                _ => false,
            };
            if still_valid {
                if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                    let linear = 10.0_f64.powf(result.gain_db as f64 / 20.0);
                    apply_normalize_gain_with_perf(
                        player,
                        fs_idx,
                        stream_index,
                        linear,
                        result.gain_db,
                        "scan_provisional",
                    );
                    if was_playing && player.applied_audio_stream_index() == Some(stream_index) {
                        player.set_playing_internal(
                            true,
                            crate::video::InternalContinuation::Normalize,
                        );
                        player.set_audio_preroll_suspended(false);
                    }
                }
                self.normalize_ui_states.insert(
                    crate::app::normalize::NormalizeTargetKey::new(
                        fs_idx,
                        file_path.clone(),
                        stream_index,
                    ),
                    NormalizeUiState::ProvisionalApplied {
                        gain_db: result.gain_db,
                    },
                );
                if let Some(state) = self.normalize_state.as_mut() {
                    if state.fs_idx == fs_idx
                        && state.file_path == file_path
                        && state.stream_index == stream_index
                    {
                        state.provisional_applied = true;
                        state.provisional_result = Some(result);
                    }
                }
            }
            self.emit_normalize_scan_diagnostic(
                fs_idx,
                &file_path,
                "normalize_scan_provisional",
                if still_valid { "applied" } else { "stale" },
                Some(result.gain_db),
            );
            return;
        }
        // 2. 完了確定: state を所有してから後処理
        let Some(state) = self.normalize_state.take() else {
            return;
        };
        let target_milli = state.target_lufs_milli;
        // 3. stale fs_idx 復活防止
        let still_valid = match self.fs_cache.get(&state.fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => player.path() == state.file_path.as_path(),
            _ => false,
        };
        let key = crate::app::normalize::NormalizeTargetKey::new(
            state.fs_idx,
            state.file_path.clone(),
            state.stream_index,
        );
        match msg {
            Some(Ok(crate::app::normalize::NormalizeMessage::Done(result))) => {
                // A completed scan belongs to its exact stream, even after a later selection.
                if let Some(db) = self.audio_normalize_db.as_ref() {
                    let _ = db.upsert(&state.file_path, state.stream_index, &result);
                }
                self.normalize_auto_scan_suppressed.remove(&key);
                if still_valid {
                    if let Some(FsCacheEntry::Video { player, .. }) =
                        self.fs_cache.get(&state.fs_idx)
                    {
                        let linear = 10.0_f64.powf(result.gain_db as f64 / 20.0);
                        apply_normalize_gain_with_perf(
                            player,
                            state.fs_idx,
                            state.stream_index,
                            linear,
                            result.gain_db,
                            "scan_done",
                        );
                        if state.was_playing
                            && player.applied_audio_stream_index() == Some(state.stream_index)
                        {
                            player.set_playing_internal(
                                true,
                                crate::video::InternalContinuation::Normalize,
                            );
                            player.set_audio_preroll_suspended(false);
                        }
                    }
                    self.normalize_ui_states.insert(
                        key.clone(),
                        NormalizeUiState::OnApplied {
                            gain_db: result.gain_db,
                        },
                    );
                }
                let _ = target_milli; // suppress unused warning
                self.emit_normalize_scan_diagnostic(
                    state.fs_idx,
                    &state.file_path,
                    "normalize_scan_terminal",
                    if still_valid { "done" } else { "done_stale" },
                    Some(result.gain_db),
                );
            }
            Some(Ok(crate::app::normalize::NormalizeMessage::Cancelled))
            | Some(Ok(crate::app::normalize::NormalizeMessage::Error(_)))
            | Some(Err(())) => {
                if let Some(Ok(crate::app::normalize::NormalizeMessage::Error(ref m))) = msg {
                    crate::logger::log(format!("normalize-scan error: {m}"));
                }
                let status = match &msg {
                    Some(Ok(crate::app::normalize::NormalizeMessage::Cancelled)) => "cancelled",
                    Some(Ok(crate::app::normalize::NormalizeMessage::Error(_))) => "error",
                    Some(Err(())) => "disconnected",
                    _ => "unknown",
                };
                self.normalize_auto_scan_suppressed.insert(key.clone());
                // DB に書かない、グローバル ON は維持、UI 状態を OnUnmeasured に戻す
                if still_valid {
                    if let Some(provisional) = state.provisional_result {
                        self.normalize_ui_states.insert(
                            key.clone(),
                            NormalizeUiState::ProvisionalApplied {
                                gain_db: provisional.gain_db,
                            },
                        );
                    } else {
                        if let Some(FsCacheEntry::Video { player, .. }) =
                            self.fs_cache.get(&state.fs_idx)
                        {
                            player.set_normalize_gain_for_stream(state.stream_index, 1.0);
                            if state.was_playing
                                && player.applied_audio_stream_index() == Some(state.stream_index)
                            {
                                player.set_playing_internal(
                                    true,
                                    crate::video::InternalContinuation::Normalize,
                                );
                                player.set_audio_preroll_suspended(false);
                            }
                        }
                        self.normalize_ui_states
                            .insert(key, NormalizeUiState::OnUnmeasured);
                    }
                }
                self.emit_normalize_scan_diagnostic(
                    state.fs_idx,
                    &state.file_path,
                    "normalize_scan_terminal",
                    if still_valid {
                        status
                    } else {
                        "stale_terminal"
                    },
                    state.provisional_result.map(|result| result.gain_db),
                );
            }
            Some(Ok(crate::app::normalize::NormalizeMessage::Provisional(_))) => {
                // Provisional は上で state を残したまま処理済み。ここには通常到達しない。
            }
            None => {
                // unreachable - try_recv が Empty なら return 済み、Disconnected なら Some(Err(()))
            }
        }
    }

    /// fs_idx 単位の normalize state を cleanup (close_fullscreen / fs_cache evict 時に呼ぶ)。
    #[cfg(windows)]
    pub(super) fn cleanup_normalize_state_for_fs_idx(&mut self, fs_idx: usize) {
        self.normalize_ui_states
            .retain(|key, _| key.fs_idx != fs_idx);
        self.normalize_auto_scan_suppressed
            .retain(|key| key.fs_idx != fs_idx);
        // 同 fs_idx のスキャン中なら state を持ち去って捨てる (= 新規スキャン即開始可能に)
        let should_drop = self
            .normalize_state
            .as_ref()
            .map(|s| s.owner_context_id == self.projected_viewer_context_id() && s.fs_idx == fs_idx)
            .unwrap_or(false);
        if should_drop {
            if let Some(state) = self.normalize_state.take() {
                state.cancel();
                self.emit_normalize_scan_diagnostic(
                    state.fs_idx,
                    &state.file_path,
                    "normalize_scan_terminal",
                    "owner_cleanup",
                    state.provisional_result.map(|result| result.gain_db),
                );
            }
        }
    }

    /// Open installs the Pending default; VideoInfo later starts the stream-specific lookup.
    #[cfg(windows)]
    pub(super) fn init_normalize_state_for_opened_video(&mut self, fs_idx: usize) {
        use crate::video::normalize_types::NormalizeUiState;
        self.normalize_ui_states
            .retain(|key, _| key.fs_idx != fs_idx);
        self.normalize_auto_scan_suppressed
            .retain(|key| key.fs_idx != fs_idx);
        let stream = match self.fs_cache.get(&fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => {
                player.reset_normalize_gains(self.settings.audio_normalize_enabled);
                player
                    .info()
                    .and_then(|info| info.opened_audio_stream_index)
            }
            _ => return,
        };
        if let Some(stream_index) = stream {
            if self.settings.audio_normalize_enabled {
                self.start_normalize_lookup_for_stream(fs_idx, stream_index);
            } else {
                self.set_normalize_ui_state_for_player(fs_idx, NormalizeUiState::Off);
            }
        }
        self.emit_audio_output_binding(
            fs_idx,
            "normalize_state_initialized",
            self.viewer_presentation,
        );
    }

    /// native overlay にノーマライズ UI 状態 + 進捗 snapshot を配信する。
    /// `App::update` から毎フレーム呼ぶ。
    #[cfg(windows)]
    pub(super) fn sync_native_video_normalize_state(&self, fs_idx: usize) {
        use crate::video::normalize_types::{
            NormalizeOverlayState, NormalizeProgressSnapshot, NormalizeUiState,
        };
        let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) else {
            return;
        };
        let ui_state = self.normalize_ui_state_for_player(fs_idx);
        let progress = if matches!(ui_state, NormalizeUiState::Scanning) {
            self.normalize_state
                .as_ref()
                .filter(|s| {
                    s.owner_context_id == self.projected_viewer_context_id()
                        && s.fs_idx == fs_idx
                        && player.applied_audio_stream_index() == Some(s.stream_index)
                })
                .map(|s| NormalizeProgressSnapshot {
                    pts_processed_ms: s
                        .progress
                        .pts_processed_ms
                        .load(std::sync::atomic::Ordering::Acquire),
                    duration_ms: s
                        .progress
                        .duration_ms
                        .load(std::sync::atomic::Ordering::Acquire),
                    indeterminate: s
                        .progress
                        .indeterminate
                        .load(std::sync::atomic::Ordering::Acquire),
                })
        } else {
            None
        };
        player.set_native_normalize_state(NormalizeOverlayState { ui_state, progress });
    }

    #[cfg(windows)]
    pub(super) fn handle_native_video_set_volume_command(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        volume: f64,
        persist: bool,
    ) {
        if self.fullscreen_idx != Some(fs_idx) {
            return;
        }
        let volume = if volume.is_finite() {
            crate::settings::clamp_video_volume(volume)
        } else {
            return;
        };
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            player.set_volume(volume);
            self.settings.video_volume = volume;
            if persist {
                self.settings.save();
            }
            self.mark_native_video_hud_activity(ctx);
        }
    }

    #[cfg(windows)]
    pub(super) fn handle_video_playback_speed_command(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        speed: f64,
    ) {
        if self.fullscreen_idx != Some(fs_idx) {
            return;
        }
        let speed = crate::video::clock::clamp_playback_speed(speed);
        self.video_playback_speed = speed;
        if (self.settings.video_playback_speed - speed).abs() > 1.0e-9 {
            self.settings.video_playback_speed = speed;
            self.settings.save();
        }
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            player.set_playback_speed(speed);
            self.mark_native_video_hud_activity(ctx);
        }
    }

    #[cfg(windows)]
    pub(super) fn handle_native_video_request_seek_thumbnail(
        &mut self,
        fs_idx: usize,
        target_secs: f64,
        bar_width_points: f64,
        pixels_per_point: f64,
    ) {
        if self.fullscreen_idx != Some(fs_idx) {
            return;
        }
        let path = match self.fs_cache.get(&fs_idx) {
            Some(FsCacheEntry::Video { player, .. })
                if player.error().is_none() && target_secs.is_finite() =>
            {
                let Some(info) = player.info() else {
                    return;
                };
                let target_secs = target_secs.max(0.0);
                let tolerance_secs =
                    crate::video::thumbnail::effective_tolerance_from_physical_pixels(
                        self.settings.video_seek_thumbnail_tolerance_secs,
                        info.duration_secs,
                        bar_width_points,
                        pixels_per_point,
                    );
                player.request_native_hover_thumbnail(target_secs, tolerance_secs);
                Some(player.path().clone())
            }
            _ => None,
        };
        let Some(path) = path else {
            return;
        };
        self.ensure_fullscreen_video_marker_cache(fs_idx);
        let pinned = self
            .fullscreen_video_marker_snapshot(fs_idx, &path)
            .0
            .is_some();
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            player.set_native_hover_preview_pinned(pinned);
        }
        self.sync_native_video_timeline_markers(fs_idx);
    }

    #[cfg(windows)]
    pub(crate) fn sync_native_video_timeline_markers(&mut self, fs_idx: usize) {
        // 音声ファイルと動画→音声モードは egui の音楽ビューが表示を所有し、native
        // presenter の jump panel / marker thumbnail cache は使わない。ここを呼び出し元
        // だけで gate すると、毎フレーム同期や mouse-move、bookmark 更新などの sibling
        // entry point から再侵入できるため、ownership boundary で一括して止める。
        //
        // `fullscreen_video_marker_path` も同じ述語で None を返すが、guard が無かった旧実装は
        // ensure で cache を破棄した後、player.path から fallback snapshot を毎フレーム構築した。
        // その結果、worker cache に残った marker frame を WebP 再 encode → SQLite UPDATE し続け、
        // bookmark 数に比例して UI thread を塞いでいた。VST host 表示中の動画→音声モードは
        // `fs_music_view_active` が false (= native presenter が表示所有者) なので従来どおり同期する。
        if self.fs_music_view_active(fs_idx) {
            return;
        }
        self.ensure_fullscreen_video_marker_cache(fs_idx);
        let (path, chapters) = {
            let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) else {
                return;
            };
            if player.error().is_some() {
                return;
            };
            (
                player.path().clone(),
                player
                    .info()
                    .map(|info| info.chapters.clone())
                    .unwrap_or_default(),
            )
        };
        let mut markers: Vec<crate::video::native_presenter::NativeOverlayTimelineMarker> =
            Vec::new();
        let mut entries: Vec<JumpEntryWork> = Vec::new();
        let snapshot = self.fullscreen_video_marker_cached_snapshot(fs_idx, &path);

        struct JumpEntryWork {
            entry: crate::video::native_presenter::NativeOverlayJumpEntry,
            cached: Option<VideoMarkerCachedThumbnail>,
            refresh_cached: bool,
            save_target: MarkerThumbSaveTarget,
        }

        if let Some(pts_secs) = snapshot.pin_pts {
            markers.push(
                crate::video::native_presenter::NativeOverlayTimelineMarker {
                    pts_secs,
                    kind: crate::video::native_presenter::NativeOverlayTimelineMarkerKind::Pin,
                },
            );
            entries.push(JumpEntryWork {
                entry: crate::video::native_presenter::NativeOverlayJumpEntry {
                    pts_secs,
                    kind: crate::video::native_presenter::NativeOverlayTimelineMarkerKind::Pin,
                    title: Some("代表フレーム".to_string()),
                    bookmark_id: None,
                    thumbnail: None,
                },
                cached: snapshot.pin_thumbnail.clone(),
                refresh_cached: !snapshot.pin_thumb_current,
                save_target: MarkerThumbSaveTarget::Pin,
            });
        }
        for bookmark in snapshot.bookmarks {
            markers.push(
                crate::video::native_presenter::NativeOverlayTimelineMarker {
                    pts_secs: bookmark.pts_secs,
                    kind: crate::video::native_presenter::NativeOverlayTimelineMarkerKind::Bookmark,
                },
            );
            entries.push(JumpEntryWork {
                entry: crate::video::native_presenter::NativeOverlayJumpEntry {
                    pts_secs: bookmark.pts_secs,
                    kind: crate::video::native_presenter::NativeOverlayTimelineMarkerKind::Bookmark,
                    title: bookmark.title.clone(),
                    bookmark_id: Some(bookmark.id),
                    thumbnail: None,
                },
                cached: snapshot.bookmark_thumbnails.get(&bookmark.id).cloned(),
                refresh_cached: false,
                save_target: MarkerThumbSaveTarget::Bookmark { id: bookmark.id },
            });
        }
        for chapter in chapters {
            markers.push(
                crate::video::native_presenter::NativeOverlayTimelineMarker {
                    pts_secs: chapter.start_secs,
                    kind: crate::video::native_presenter::NativeOverlayTimelineMarkerKind::Chapter,
                },
            );
            let chapter_key = crate::video_chapter_thumbs::chapter_start_key(chapter.start_secs);
            entries.push(JumpEntryWork {
                entry: crate::video::native_presenter::NativeOverlayJumpEntry {
                    pts_secs: chapter.start_secs,
                    kind: crate::video::native_presenter::NativeOverlayTimelineMarkerKind::Chapter,
                    title: chapter.title.clone(),
                    bookmark_id: None,
                    thumbnail: None,
                },
                cached: snapshot.chapter_thumbnails.get(&chapter_key).cloned(),
                refresh_cached: false,
                save_target: MarkerThumbSaveTarget::Chapter,
            });
        }
        markers.retain(|marker| marker.pts_secs.is_finite() && marker.pts_secs >= 0.0);
        markers.sort_by(|a, b| {
            a.pts_secs
                .partial_cmp(&b.pts_secs)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        entries.retain(|work| work.entry.pts_secs.is_finite() && work.entry.pts_secs >= 0.0);
        entries.sort_by(|a, b| {
            a.entry
                .pts_secs
                .partial_cmp(&b.entry.pts_secs)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        let mut pending_saves = Vec::new();
        let output_entries = {
            let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) else {
                return;
            };
            let requested_thumb = std::cell::Cell::new(false);
            let mut make_thumbnail =
                |pts_secs: f64,
                 cached: Option<&VideoMarkerCachedThumbnail>,
                 refresh_cached: bool,
                 save_target: MarkerThumbSaveTarget|
                 -> Option<crate::video::native_presenter::NativeOverlayThumbnail> {
                    if refresh_cached || cached.is_none() {
                        if let Some(thumb) = player.nearest_seek_thumbnail(pts_secs, 0.0) {
                            let native = crate::video::native_presenter::NativeOverlayThumbnail {
                                target_secs: thumb.target_secs,
                                match_tolerance_secs: 0.0,
                                width: thumb.width,
                                height: thumb.height,
                                rgba: thumb.rgba,
                            };
                            if let (Some(thumb_webp), Some(cached_thumb)) = (
                                encode_native_overlay_thumbnail_webp(&native),
                                VideoMarkerCachedThumbnail::from_native_overlay_thumbnail(
                                    pts_secs, &native,
                                ),
                            ) {
                                pending_saves.push(match save_target {
                                    MarkerThumbSaveTarget::Pin => MarkerThumbSave::Pin {
                                        pts_secs,
                                        thumb_webp,
                                        cached: cached_thumb,
                                    },
                                    MarkerThumbSaveTarget::Bookmark { id } => {
                                        MarkerThumbSave::Bookmark {
                                            id,
                                            thumb_webp,
                                            cached: cached_thumb,
                                        }
                                    }
                                    MarkerThumbSaveTarget::Chapter => MarkerThumbSave::Chapter {
                                        pts_secs,
                                        thumb_webp,
                                        cached: cached_thumb,
                                    },
                                });
                            }
                            return Some(native);
                        }
                        if !requested_thumb.get() {
                            requested_thumb.set(player.request_marker_thumbnail_warmup(pts_secs));
                        }
                    }
                    cached.map(VideoMarkerCachedThumbnail::to_native_overlay_thumbnail)
                };
            entries
                .into_iter()
                .map(|mut work| {
                    work.entry.thumbnail = make_thumbnail(
                        work.entry.pts_secs,
                        work.cached.as_ref(),
                        work.refresh_cached,
                        work.save_target,
                    );
                    work.entry
                })
                .collect::<Vec<_>>()
        };
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            player.set_native_timeline_markers(markers);
            player.set_native_jump_entries(output_entries);
        }
        for save in pending_saves {
            self.persist_native_video_marker_thumbnail(fs_idx, &path, save);
        }
    }

    #[cfg(windows)]
    fn persist_native_video_marker_thumbnail(
        &mut self,
        fs_idx: usize,
        path: &std::path::Path,
        save: MarkerThumbSave,
    ) {
        match save {
            MarkerThumbSave::Pin {
                pts_secs,
                thumb_webp,
                cached,
            } => {
                let Some(db) = self.video_pin_db.as_ref() else {
                    return;
                };
                // DB に同じ pin 位置の現行サムネが既にあるなら書き直さない (dirty も
                // 立てない)。マーカーキャッシュは App-global のため、メイン側の
                // フォルダ再ロード (close_fullscreen) で破棄→再構築されるたびに
                // pending_saves が同一 WebP をここへ再発行する。無条件に set_pin +
                // dirty すると「dirty → メイン再ロード → キャッシュ再構築 → また
                // dirty」の自己ループになり、~50ms 周期の再ロード連打で全動画サムネが
                // Pending (黒) に固着する (実機 2026-07-10、§1.7 メディア別窓 + P ピン)。
                // in-memory キャッシュ側の表示フィールドだけ同期して終了する。
                // 許容制限 (Sol P2): 照合はメタ (pts) のみで blob 内容は見ない。同一パスで
                // 動画ファイル自体を差し替えた場合など、旧フレームが DB に残り得るが、
                // byte 比較は抽出フレームの揺らぎで再ループするリスクがあるため採らない
                // (ピンを付け直せば pts が変わり回復する)。
                let db_thumb_current = db.lookup_meta(path).is_some_and(|meta| {
                    (meta.pin_pts_secs - pts_secs).abs() < 1e-3 && meta.thumb_is_current()
                });
                if db_thumb_current {
                    if let Some(cache) = self
                        .fullscreen_video_marker_cache
                        .as_mut()
                        .filter(|cache| cache.fs_idx == fs_idx && cache.path.as_path() == path)
                    {
                        cache.pin_pts = Some(pts_secs);
                        cache.pin_thumbnail = Some(cached);
                        cache.pin_thumb_current = true;
                    }
                    return;
                }
                match db.set_pin(path, pts_secs, &thumb_webp) {
                    Ok(()) => {
                        self.caption_display.clear();
                        self.auto_tag_display.clear();
                        self.video_thumb_overrides_dirty_paths
                            .insert(path.to_path_buf());
                        if let Some(cache) = self
                            .fullscreen_video_marker_cache
                            .as_mut()
                            .filter(|cache| cache.fs_idx == fs_idx && cache.path.as_path() == path)
                        {
                            cache.pin_pts = Some(pts_secs);
                            cache.pin_thumbnail = Some(cached);
                            cache.pin_thumb_current = true;
                        }
                        crate::logger::log(format!(
                            "video marker thumb cached: pin pts={pts_secs:.2}s webp={}B {}",
                            thumb_webp.len(),
                            path.file_name().and_then(|n| n.to_str()).unwrap_or("?")
                        ));
                    }
                    Err(e) => {
                        crate::logger::log(format!("video marker pin thumb cache failed: {e}"))
                    }
                }
            }
            MarkerThumbSave::Bookmark {
                id,
                thumb_webp,
                cached,
            } => {
                let Some(db) = self.video_bookmark_db.as_ref() else {
                    return;
                };
                match db.update_thumb(id, &thumb_webp) {
                    Ok(()) => {
                        if let Some(cache) = self
                            .fullscreen_video_marker_cache
                            .as_mut()
                            .filter(|cache| cache.fs_idx == fs_idx && cache.path.as_path() == path)
                        {
                            cache.bookmark_thumbnails.insert(id, cached);
                        }
                        crate::logger::log(format!(
                            "video marker thumb cached: bookmark id={id} webp={}B {}",
                            thumb_webp.len(),
                            path.file_name().and_then(|n| n.to_str()).unwrap_or("?")
                        ));
                    }
                    Err(e) => {
                        crate::logger::log(format!("video marker bookmark thumb cache failed: {e}"))
                    }
                }
            }
            MarkerThumbSave::Chapter {
                pts_secs,
                thumb_webp,
                cached,
            } => {
                let Some(db) = self.video_chapter_thumb_db.as_ref() else {
                    return;
                };
                match db.set(path, pts_secs, &thumb_webp) {
                    Ok(()) => {
                        if let Some(cache) = self
                            .fullscreen_video_marker_cache
                            .as_mut()
                            .filter(|cache| cache.fs_idx == fs_idx && cache.path.as_path() == path)
                        {
                            cache.chapter_thumbnails.insert(
                                crate::video_chapter_thumbs::chapter_start_key(pts_secs),
                                cached,
                            );
                        }
                        crate::logger::log(format!(
                            "video marker thumb cached: chapter pts={pts_secs:.2}s webp={}B {}",
                            thumb_webp.len(),
                            path.file_name().and_then(|n| n.to_str()).unwrap_or("?")
                        ));
                    }
                    Err(e) => {
                        crate::logger::log(format!("video marker chapter thumb cache failed: {e}"))
                    }
                }
            }
        }
    }

    /// 動画 native overlay 用のタグ候補カタログを `NativeOverlayTagDef` の Arc として返す。
    /// 初回 (またはタグ変更後) のみ構築し、以降は Arc clone を返すだけ。
    #[cfg(windows)]
    fn cached_native_overlay_tag_choices(
        &mut self,
    ) -> std::sync::Arc<[crate::video::native_presenter::NativeOverlayTagDef]> {
        if let Some(cached) = self.native_overlay_tag_choices_cache.as_ref() {
            return cached.clone();
        }
        let built: std::sync::Arc<[_]> = self
            .cached_tag_choice_catalog()
            .into_iter()
            .map(|tag| crate::video::native_presenter::NativeOverlayTagDef {
                name: tag.name,
                tag_key: tag.tag_key,
                count: tag.count,
                pinned: tag.pinned,
                last_applied_at: tag.last_applied_at,
            })
            .collect();
        self.native_overlay_tag_choices_cache = Some(built.clone());
        built
    }

    /// 動画 native overlay 用のピン留めタグ (常時表示ボタン) を Arc として返す。
    /// `last_applied_at` はカタログから引く。タグ変更後のみ再構築する。
    #[cfg(windows)]
    fn cached_native_overlay_shortcut_tags(
        &mut self,
    ) -> std::sync::Arc<[crate::video::native_presenter::NativeOverlayTagDef]> {
        if let Some(cached) = self.native_overlay_shortcut_tags_cache.as_ref() {
            return cached.clone();
        }
        let catalog = self.cached_native_overlay_tag_choices();
        let built: std::sync::Arc<[_]> = self
            .settings
            .tags
            .iter()
            .filter(|tag| tag.show_shortcut)
            .map(|tag| crate::video::native_presenter::NativeOverlayTagDef {
                name: tag.name.clone(),
                tag_key: tag.tag_key.clone(),
                count: 0,
                pinned: true,
                last_applied_at: catalog
                    .iter()
                    .find(|choice| choice.tag_key == tag.tag_key)
                    .map(|choice| choice.last_applied_at)
                    .unwrap_or(0),
            })
            .collect();
        self.native_overlay_shortcut_tags_cache = Some(built.clone());
        built
    }

    #[cfg(windows)]
    fn native_overlay_shortcut_labels(
        &self,
    ) -> crate::video::native_presenter::NativeOverlayShortcutLabels {
        let chord_list = |action| {
            let labels = self.keymap.chord_labels(action);
            (!labels.is_empty()).then(|| labels.join(" / "))
        };
        crate::video::native_presenter::NativeOverlayShortcutLabels {
            play_pause: chord_list(KeyAction::VideoPlayPause),
            seek_start: self.keymap.first_chord_label(KeyAction::VideoSeekStart),
            volume_up: self.keymap.first_chord_label(KeyAction::VideoVolumeUp),
            volume_down: self.keymap.first_chord_label(KeyAction::VideoVolumeDown),
            next_file: self.keymap.first_chord_label(KeyAction::VideoNextFile),
            prev_file: self.keymap.first_chord_label(KeyAction::VideoPrevFile),
            mute: self.keymap.first_chord_label(KeyAction::VideoMute),
            loop_mode: self.keymap.first_chord_label(KeyAction::VideoLoop),
            marker_prev: self.keymap.first_chord_label(KeyAction::VideoMarkerPrev),
            marker_next: self.keymap.first_chord_label(KeyAction::VideoMarkerNext),
            pin: self.keymap.first_chord_label(KeyAction::VideoPin),
            perf_overlay: self.keymap.first_chord_label(KeyAction::VideoPerfOverlay),
            window_mode: self.keymap.first_chord_label(KeyAction::FsToggleWindowMode),
            display_mirror: self
                .keymap
                .first_chord_label(KeyAction::FsDisplayMirrorToggle),
            detached_viewer: self
                .keymap
                .first_chord_label(KeyAction::ToggleDetachedViewerMode),
            tile_mode: self.keymap.first_chord_label(KeyAction::VideoTileMode),
            bookmark: self.keymap.first_chord_label(KeyAction::VideoBookmark),
            capture: self.keymap.first_chord_label(KeyAction::VideoCapture),
            toggle_audio_mode: self
                .keymap
                .first_chord_label(KeyAction::VideoToggleAudioMode),
            panorama: self.keymap.first_chord_label(KeyAction::FsPanorama),
            panorama_projection: self
                .keymap
                .first_chord_label(KeyAction::FsPanoramaProjection),
        }
    }

    #[cfg(windows)]
    fn native_video_help_includes_row(row: &CommandDisplayRow) -> bool {
        match row.spec.action {
            KeyAction::ToggleAlwaysOnTop
            | KeyAction::ViewCvdSimToggle
            | KeyAction::ViewCvdSimCycle
            | KeyAction::ViewCvdSimProtan
            | KeyAction::ViewCvdSimDeutan
            | KeyAction::ViewCvdSimTritan
            | KeyAction::ViewCvdSimAchromat
            | KeyAction::ClearVideoMediaMemory
            | KeyAction::ClearBookResumePositions
            | KeyAction::ToggleDetachedViewerMode
            | KeyAction::FsDisplayMirrorToggle
            | KeyAction::FsToggleWindowMode
            | KeyAction::FsBackToList
            | KeyAction::FsCtrlNavPrev
            | KeyAction::FsCtrlNavNext
            | KeyAction::FsListOrderPrev
            | KeyAction::FsListOrderNext
            | KeyAction::FsSiblingPrev
            | KeyAction::FsSiblingNext => true,
            action if action.is_location_navigation_action() => !row.shortcut_labels.is_empty(),
            KeyAction::VideoCompareToggle
            | KeyAction::VideoCompareCycle
            | KeyAction::VideoCompareWipe
            | KeyAction::VideoCompareDiff => false,
            _ => matches!(row.spec.scope, CommandScope::Rating | CommandScope::FsVideo),
        }
    }

    #[cfg(windows)]
    fn build_native_overlay_shortcut_help(
        &self,
    ) -> crate::video::native_presenter::NativeOverlayShortcutHelp {
        use crate::video::native_presenter::{
            NativeOverlayShortcutHelp, NativeOverlayShortcutHelpRow,
            NativeOverlayShortcutHelpSection,
        };

        const FIXED_ROWS: &[(&str, &str)] = &[
            ("?", "このショートカット一覧を表示する"),
            (
                "Esc",
                "一覧へ戻る。タイルモード中は先にタイルモードを閉じる",
            ),
            (
                "← / →",
                "中シークで戻る / 進む。タイルモード中はタイルカーソルを移動する",
            ),
            ("マウスホイール", "前または次の項目へ移動する"),
            ("Ctrl+ホイール", "タイルモード中はタイル列数を変更する"),
        ];

        let rows = self
            .keymap
            .command_display_rows_for_active_scopes(FS_VIDEO_ACTIVE_SCOPES, false)
            .into_iter()
            .filter(Self::native_video_help_includes_row)
            .collect::<Vec<_>>();

        let sections = FS_VIDEO_ACTIVE_SCOPES
            .iter()
            .filter_map(|scope| {
                let section_rows = rows
                    .iter()
                    .filter(|row| row.spec.scope == *scope && !row.shortcut_labels.is_empty())
                    .map(|row| NativeOverlayShortcutHelpRow {
                        keys: row.shortcut_labels.join(" / "),
                        description: row.spec.description().to_string(),
                    })
                    .collect::<Vec<_>>();
                (!section_rows.is_empty()).then(|| NativeOverlayShortcutHelpSection {
                    title: scope.description().to_string(),
                    rows: section_rows,
                })
            })
            .collect();

        let fixed_rows = FIXED_ROWS
            .iter()
            .map(|(keys, description)| NativeOverlayShortcutHelpRow {
                keys: if *keys == "?" {
                    self.keymap.context_shortcuts_help_label()
                } else {
                    (*keys).to_string()
                },
                description: (*description).to_string(),
            })
            .collect();

        let video_zoom_rows = [
            ("マウスホイール".to_string(), "拡大 / 縮小".to_string()),
            ("左ドラッグ".to_string(), "表示位置を移動".to_string()),
            (
                self.keymap.chord_labels(KeyAction::FsPanorama).join(" / "),
                "拡大表示を終了".to_string(),
            ),
            (
                "上バーのリセット".to_string(),
                "表示位置と倍率を戻す".to_string(),
            ),
        ]
        .into_iter()
        .map(|(keys, description)| NativeOverlayShortcutHelpRow { keys, description })
        .collect();

        let touch_rows = [
            ("中央をタップ", "HUD を表示 / 非表示"),
            ("左をタップ", "中シークで戻る"),
            ("右をタップ", "中シークで進む"),
        ]
        .into_iter()
        .map(|(keys, description)| NativeOverlayShortcutHelpRow {
            keys: keys.to_string(),
            description: description.to_string(),
        })
        .collect();

        NativeOverlayShortcutHelp {
            sections,
            video_zoom_rows,
            touch_rows,
            fixed_rows,
        }
    }

    #[cfg(windows)]
    fn cached_native_overlay_shortcut_help(
        &mut self,
    ) -> std::sync::Arc<crate::video::native_presenter::NativeOverlayShortcutHelp> {
        if let Some(cached) = self.native_overlay_shortcut_help_cache.as_ref() {
            return cached.clone();
        }
        let built = std::sync::Arc::new(self.build_native_overlay_shortcut_help());
        self.native_overlay_shortcut_help_cache = Some(built.clone());
        built
    }

    #[cfg(windows)]
    fn native_video_view_input_available(&self, fs_idx: usize) -> bool {
        self.fullscreen_idx == Some(fs_idx)
            && self.video_audio_mode != Some(fs_idx)
            && self
                .music_vst_shell
                .as_ref()
                .is_none_or(|shell| shell.fs_idx != fs_idx)
    }

    #[cfg(windows)]
    fn native_video_zoom_available(&self, fs_idx: usize) -> bool {
        if !self.native_video_view_input_available(fs_idx) || self.detect_panorama(fs_idx).is_some()
        {
            return false;
        }
        matches!(
            self.fs_cache.get(&fs_idx),
            Some(FsCacheEntry::Video { player, .. })
                if player.info().is_some() && player.panorama_detection().is_some()
        )
    }

    #[cfg(windows)]
    fn native_video_zoom_source_geometry(
        &self,
        fs_idx: usize,
    ) -> Option<crate::video::zoom_view::VideoZoomSourceGeometry> {
        let FsCacheEntry::Video { player, .. } = self.fs_cache.get(&fs_idx)? else {
            return None;
        };
        let info = player.info()?;
        Some(crate::video::zoom_view::VideoZoomSourceGeometry::new(
            info.width,
            info.height,
            info.sar_num,
            info.sar_den,
            crate::video::display_metadata::effective_display_orientation(
                info.orientation,
                crate::video::display_metadata::user_rotation_orientation(
                    self.video_user_rotation_for_path(player.path()),
                ),
                self.display_mirror.0,
                self.is_panorama_mode_active(fs_idx),
            ),
        ))
    }

    #[cfg(windows)]
    fn native_video_zoom_input_region(
        &self,
        fs_idx: usize,
    ) -> Option<crate::video::native_presenter::NativeVideoInputRegion> {
        let FsCacheEntry::Video { player, .. } = self.fs_cache.get(&fs_idx)? else {
            return None;
        };
        player
            .native_overlay_input_routing_snapshot()
            .video_region
            .or_else(|| {
                self.native_video_overlay_geometry_points(fs_idx)
                    .map(
                        |(size, _)| crate::video::native_presenter::NativeVideoInputRegion {
                            origin_points: [0.0, 0.0],
                            size_points: [size.x, size.y],
                        },
                    )
            })
    }

    #[cfg(windows)]
    pub(crate) fn sync_native_video_zoom_state(&self, fs_idx: usize) {
        let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) else {
            return;
        };
        let state = self
            .native_video_zoom_input_active(fs_idx)
            .then_some(self.video_zoom_state)
            .flatten();
        player.set_native_video_zoom_state(state);
    }

    #[cfg(windows)]
    pub(crate) fn sync_native_video_panorama_state(&self, fs_idx: usize) {
        let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) else {
            return;
        };
        let panorama_pose = self
            .is_panorama_mode_active(fs_idx)
            .then(|| {
                self.panorama_state()
                    .map(|state| (state.pose(), self.compute_pano_uv_transform(fs_idx)))
            })
            .flatten();
        player.set_native_panorama_pose(panorama_pose);
    }

    #[cfg(windows)]
    pub(crate) fn native_video_panorama_input_active(&self, fs_idx: usize) -> bool {
        self.native_video_view_input_available(fs_idx) && self.is_panorama_mode_active(fs_idx)
    }

    #[cfg(windows)]
    pub(crate) fn native_video_zoom_input_active(&self, fs_idx: usize) -> bool {
        self.native_video_view_input_available(fs_idx)
            && self.detect_panorama(fs_idx).is_none()
            && self.video_zoom_state.is_some()
    }

    #[cfg(windows)]
    fn apply_native_video_panorama_drag(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        delta_points: egui::Vec2,
        viewport_height_points: f32,
    ) -> bool {
        if !self.native_video_panorama_input_active(fs_idx) {
            return false;
        }
        let changed = self
            .panorama_state_mut()
            .is_some_and(|state| state.apply_drag_delta(delta_points, viewport_height_points));
        if changed {
            self.sync_native_video_panorama_state(fs_idx);
            self.request_native_video_hud_repaint(ctx);
        }
        true
    }

    #[cfg(windows)]
    pub(crate) fn apply_native_video_panorama_wheel(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        wheel_delta: i32,
    ) -> bool {
        if !self.native_video_panorama_input_active(fs_idx) {
            return false;
        }
        let changed = self
            .panorama_state_mut()
            .is_some_and(|state| state.apply_wheel_delta(wheel_delta as f32));
        if changed {
            self.sync_native_video_panorama_state(fs_idx);
            self.request_native_video_hud_repaint(ctx);
        }
        // The panorama owns every wheel event, including no-op deltas at FOV limits.
        true
    }

    #[cfg(windows)]
    fn reset_native_video_panorama(&mut self, ctx: &egui::Context, fs_idx: usize) {
        if !self.native_video_panorama_input_active(fs_idx) {
            return;
        }
        if let Some(state) = self.panorama_state_mut() {
            state.reset();
        }
        self.sync_native_video_panorama_state(fs_idx);
        self.request_native_video_hud_repaint(ctx);
    }

    #[cfg(windows)]
    fn apply_native_video_zoom_wheel(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        wheel_delta: i32,
        pointer_points: [f32; 2],
    ) -> bool {
        if !self.native_video_zoom_input_active(fs_idx) {
            return false;
        }
        let Some(source) = self.native_video_zoom_source_geometry(fs_idx) else {
            return true;
        };
        let Some(region) = self.native_video_zoom_input_region(fs_idx) else {
            return true;
        };
        let pointer_in_region = [
            pointer_points[0] - region.origin_points[0],
            pointer_points[1] - region.origin_points[1],
        ];
        let changed = self.video_zoom_state.as_mut().is_some_and(|state| {
            state.apply_wheel(
                wheel_delta as f32,
                pointer_in_region,
                region.size_points,
                source,
            )
        });
        if changed {
            self.sync_native_video_zoom_state(fs_idx);
            self.request_native_video_hud_repaint(ctx);
        }
        true
    }

    #[cfg(windows)]
    fn apply_native_video_zoom_drag(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        delta_points: egui::Vec2,
        region_size_points: egui::Vec2,
    ) -> bool {
        if !self.native_video_zoom_input_active(fs_idx) {
            return false;
        }
        let Some(source) = self.native_video_zoom_source_geometry(fs_idx) else {
            return true;
        };
        let changed = self.video_zoom_state.as_mut().is_some_and(|state| {
            state.apply_drag(
                [delta_points.x, delta_points.y],
                [region_size_points.x, region_size_points.y],
                source,
            )
        });
        if changed {
            self.sync_native_video_zoom_state(fs_idx);
            self.request_native_video_hud_repaint(ctx);
        }
        true
    }

    #[cfg(windows)]
    fn reset_native_video_zoom(&mut self, ctx: &egui::Context, fs_idx: usize) {
        if !self.native_video_zoom_input_active(fs_idx) {
            return;
        }
        if let Some(state) = self.video_zoom_state.as_mut() {
            state.reset();
        }
        self.sync_native_video_zoom_state(fs_idx);
        self.request_native_video_hud_repaint(ctx);
    }

    #[cfg(windows)]
    pub(crate) fn toggle_native_video_display_mode_for_input(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
    ) {
        // Native HWND, native overlay, and egui fullscreen fallback inputs all arrive here.
        // Resolve the action only for the mounted visible video owner: `detect_panorama`
        // intentionally wins over zoom in the selector, so the owner/audio gate must run first.
        if !matches!(self.items.get(fs_idx), Some(GridItem::Video(_)))
            || !self.native_video_view_input_available(fs_idx)
        {
            return;
        }
        let target = select_native_video_display_mode_toggle(
            self.detect_panorama(fs_idx).is_some(),
            self.native_video_zoom_available(fs_idx),
        );
        self.apply_native_video_display_mode_toggle(ctx, fs_idx, target);
    }

    #[cfg(windows)]
    fn apply_native_video_display_mode_toggle(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        target: NativeVideoDisplayModeToggle,
    ) {
        match target {
            NativeVideoDisplayModeToggle::Panorama => {
                if self.video_zoom_state.take().is_some() {
                    self.sync_native_video_zoom_state(fs_idx);
                }
                self.toggle_panorama_mode(fs_idx);
            }
            NativeVideoDisplayModeToggle::VideoZoom => {
                if self.video_zoom_state.is_some() {
                    self.video_zoom_state = None;
                } else {
                    self.close_video_tile_mode();
                    if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                        player.set_native_tile_overlay(None);
                    }
                    self.video_zoom_state = Some(crate::video::zoom_view::VideoZoomState::new());
                }
                self.sync_native_video_zoom_state(fs_idx);
            }
            NativeVideoDisplayModeToggle::NoOp => return,
        }
        self.sync_native_video_metadata(fs_idx);
        self.request_native_video_hud_repaint(ctx);
    }

    #[cfg(windows)]
    /// 上下バーの固定状態を設定から読む唯一の場所。presenter の生成時 (config) と
    /// 生成後の同期 (`SetChromeSnapshot`) が同じ値を見ることを、この 1 か所で保証する。
    #[cfg(windows)]
    pub(crate) fn native_bar_lock_state(&self) -> crate::video::NativeBarLockState {
        crate::video::NativeBarLockState {
            top_locked: self.settings.video_top_bar_locked,
            bottom_lock: self.settings.video_bottom_lock(),
            fixed_bar_gap_px: self.settings.fullscreen_fixed_bar_gap_px,
            seek_strip_height: self.settings.video_seek_strip_height,
            seek_strip_height_values: self.settings.video_seek_strip_height_values,
            seek_preview_size: self.settings.video_seek_preview_size,
            seek_preview_size_values: self.settings.video_seek_preview_size_values,
            seek_hover_preview_mode: self.settings.video_seek_hover_preview_mode,
            seek_bar_with_strip: self.settings.video_seek_bar_with_strip,
        }
    }

    #[cfg(windows)]
    fn native_chrome_host_for_claim(
        &self,
        claim: super::DetachedHostClaim,
    ) -> crate::video::NativeDetachedChromeHost {
        crate::video::NativeDetachedChromeHost {
            window_id: claim.lease.window_id,
            incarnation: claim.incarnation,
            hwnd: claim.hwnd,
            borderless_applied: self
                .active_detached_session
                .is_some_and(|session| session.window_id == claim.lease.window_id)
                && self.detached_viewer_borderless_fullscreen,
        }
    }

    #[cfg(windows)]
    pub(crate) fn native_chrome_snapshot(
        &self,
        fs_idx: usize,
    ) -> crate::video::NativeChromeSnapshot {
        let generation = self
            .fs_cache
            .get(&fs_idx)
            .and_then(|entry| {
                if let FsCacheEntry::Video { player, .. } = entry {
                    player.native_committed_generation()
                } else {
                    None
                }
            })
            .unwrap_or(1)
            .max(1);
        self.native_chrome_snapshot_for_generation(generation)
    }

    #[cfg(windows)]
    fn native_chrome_snapshot_for_generation(
        &self,
        generation: u64,
    ) -> crate::video::NativeChromeSnapshot {
        let detached = self
            .detached_viewer_window_id()
            .and_then(|window_id| {
                self.detached_host_claim_for_lease(super::DetachedSessionLease { window_id })
            })
            .map(|claim| crate::video::NativeDetachedChromeFact {
                host: self.native_chrome_host_for_claim(claim),
                generation,
            });
        crate::video::NativeChromeSnapshot {
            policy: crate::video::NativeChromePolicy {
                bars: self.native_bar_lock_state(),
                side_panel_mode: self.settings.fullscreen_side_panel_mode,
                info_open: self.fs_info_panel.open,
                info_locked: self.fs_info_panel.locked,
                suppression: self.settings.fullscreen_chrome_suppression,
                notification_duration: self.settings.notification_duration,
            },
            detached,
        }
    }

    #[cfg(windows)]
    pub(crate) fn sync_mounted_native_chrome_policy(&self) {
        for (idx, entry) in &self.fs_cache {
            if let FsCacheEntry::Video { player, .. } = entry {
                player.set_native_chrome_snapshot(self.native_chrome_snapshot(*idx));
            }
        }
        // A source swap temporarily owns the output outside fs_cache. Keep the same
        // context policy and existing output generation during that ownership transfer.
        if let Some(pending) = self.native_video_source_swap_pending.as_ref() {
            pending
                .native_output
                .set_chrome_snapshot(self.native_chrome_snapshot_for_generation(
                    pending.native_output.committed_generation().max(1),
                ));
        }
    }

    #[cfg(windows)]
    pub(crate) fn sync_all_native_chrome_policy(&mut self) {
        for id in self.viewer_context_ids() {
            let _ = self.with_viewer_context(id, |app| {
                app.sync_mounted_native_chrome_policy();
            });
        }
    }

    pub(super) fn sync_native_video_metadata(&mut self, fs_idx: usize) {
        self.sync_native_video_panorama_state(fs_idx);
        self.sync_native_video_zoom_state(fs_idx);
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            player.set_native_video_display_mirror(self.display_mirror.0);
        }
        let Some(path) = self.fs_cache.get(&fs_idx).and_then(|entry| match entry {
            FsCacheEntry::Video { player, .. } => Some(player.path().clone()),
            _ => None,
        }) else {
            return;
        };
        let item_key = crate::tags_db::item_key_for_path(&path);
        self.hydrate_tags_cache_for_paths(std::slice::from_ref(&path));
        let current_tags = self.tags_cache.get(&item_key).cloned().unwrap_or_default();
        // tag_choices / shortcut_tags は Arc キャッシュからの clone (refcount bump) だけ。
        // 中身はタグ変更時のみ再構築される (cached_native_overlay_* / invalidate_tag_apply_suggestions)。
        // これでフルスクリーン動画中の毎フレーム sync が大きなカタログを作り直さなくなる。
        let tag_choices = self.cached_native_overlay_tag_choices();
        let shortcut_tags = self.cached_native_overlay_shortcut_tags();
        let shortcuts = self.native_overlay_shortcut_labels();
        let shortcut_help = self.cached_native_overlay_shortcut_help();

        // 右パネルの固定は静止画と同じ状態を使う。動画でも「タグを付けながら前後へ送る」
        // ために出したままにできる必要がある (利用者要望 2026-09-02、backlog §1.158)。

        let chrome = self.native_chrome_snapshot(fs_idx);
        let touch_video_chrome_learned = self.settings.touch_video_chrome_learned;
        // ★ レーティング (右パネル先頭。get_rating は &mut self なので player 借用より前に取る)。
        let rating = self.get_rating(fs_idx);

        let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) else {
            return;
        };
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("video")
            .to_string();
        let metadata = if let Some(info) = player.info() {
            // 動的状態を Acquire load して snapshot 化 (= overlay は毎フレーム rebuild
            // されるので、ここで読んだ値が右パネルに反映される)。
            use std::sync::atomic::Ordering;
            let last_present_path = crate::video::decoder::PresentPathSnapshot::from_atomic(
                info.dynamic.present_path.load(Ordering::Acquire),
            );
            let deinterlace_status = crate::video::decoder::DeinterlaceStatusSnapshot::from_atomic(
                info.dynamic.deinterlace_status.load(Ordering::Acquire),
            );
            let interlace_detected = info.dynamic.interlace_detected.load(Ordering::Acquire);
            crate::video::native_presenter::NativeOverlayMetadata {
                item_key: item_key.clone(),
                file_name,
                title: info.title.clone(),
                artist: info.artist.clone(),
                original_url: info.original_url.clone(),
                description: info.description.clone(),
                probe_info_available: true,
                rating,
                current_tags,
                shortcut_tags,
                tag_choices,
                width: info.width,
                height: info.height,
                duration_secs: info.duration_secs,
                video_codec: info.video_codec.clone(),
                video_decoder: info.video_decoder.clone(),
                audio_codec: info.audio_codec.clone(),
                audio_bit_rate_bps: info.audio_bit_rate_bps,
                audio_track_rows: {
                    let selection = player.audio_track_selection();
                    let deferred = selection.is_some_and(|snapshot| {
                        matches!(
                            snapshot.display_state(
                                player.engine_state_code()
                                    == crate::video::engine::actor::state_code::EOF,
                            ),
                            crate::video::AudioTrackSelectionDisplayState::Deferred
                        )
                    });
                    crate::video::audio_track_ui::audio_track_rows(info, selection, deferred)
                },
                audio_track_count: info.audio_tracks.len(),
                opened_audio_stream_index: info.opened_audio_stream_index,
                avg_fps: info.avg_fps,
                bit_rate_bps: info.bit_rate_bps,
                chapter_count: info.chapters.len(),
                hw_decode_active: info.hw_decode_active,
                gpu_path_active: info.gpu_path_active,
                d3d11va_supported: info.d3d11va_supported,
                deinterlace_mode: player.deinterlace_mode(),
                deinterlace_manual: player.deinterlace_manual(),
                display_mirror_on: self.display_mirror.0,
                detached_viewer_on: self.detached_toggle_row_state().on,
                last_present_path,
                deinterlace_status,
                interlace_detected,
                touch_video_chrome_learned,
                panorama_detection: player.panorama_detection(),
                shortcuts,
                shortcut_help: shortcut_help.clone(),
            }
        } else {
            crate::video::native_presenter::NativeOverlayMetadata {
                item_key,
                file_name,
                title: None,
                artist: None,
                original_url: None,
                description: None,
                probe_info_available: false,
                rating,
                current_tags,
                shortcut_tags,
                tag_choices,
                width: 0,
                height: 0,
                duration_secs: 0.0,
                video_codec: String::new(),
                video_decoder: String::new(),
                audio_codec: None,
                audio_bit_rate_bps: 0,
                audio_track_rows: Vec::new(),
                audio_track_count: 0,
                opened_audio_stream_index: None,
                avg_fps: 0.0,
                bit_rate_bps: 0,
                chapter_count: 0,
                hw_decode_active: false,
                gpu_path_active: false,
                d3d11va_supported: false,
                deinterlace_mode: player.deinterlace_mode(),
                deinterlace_manual: player.deinterlace_manual(),
                display_mirror_on: self.display_mirror.0,
                detached_viewer_on: self.detached_toggle_row_state().on,
                last_present_path: crate::video::decoder::PresentPathSnapshot::Pending,
                deinterlace_status: crate::video::decoder::DeinterlaceStatusSnapshot::Pending,
                interlace_detected: false,
                touch_video_chrome_learned,
                panorama_detection: None,
                shortcuts,
                shortcut_help,
            }
        };
        #[cfg(test)]
        NATIVE_METADATA_FOR_TEST.with(|slot| *slot.borrow_mut() = Some(metadata.clone()));
        player.set_native_metadata(Some(metadata));
        player.set_native_chrome_snapshot(chrome);
    }

    #[cfg(windows)]
    pub(super) fn sync_native_video_vst3_available(&self, fs_idx: usize) {
        let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) else {
            return;
        };
        // VST GUI/owner/HUD は OFF モードのメイン fullscreen だけで有効。
        // 複数ウィンドウモード / F12 detached では音声チェーンだけを維持し、UI は出さない。
        let vst3_ok = self.native_video_vst3_controls_available();
        player.set_native_vst3_available(vst3_ok);
        player.set_native_video_compact(native_vst_video_compact(
            vst3_ok,
            self.settings.vst3_gui_visible,
            self.settings.vst3_video_compact,
        ));
    }

    #[cfg(windows)]
    pub(super) fn sync_native_video_vst3_panel(&self, fs_idx: usize) {
        let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) else {
            return;
        };
        // Availability と同じ境界にそろえる。detached / 複数ウィンドウ mode では
        // panel イベントだけ残る半端な状態を作らない。
        let panel = if !self.native_video_vst3_controls_available() {
            None
        } else {
            self.build_native_video_vst3_panel()
        };
        player.set_native_vst3_panel(panel);
    }

    #[cfg(windows)]
    pub(super) fn build_native_video_vst3_panel(
        &self,
    ) -> Option<crate::video::native_presenter::NativeOverlayVst3Panel> {
        if !self.settings.vst3_enabled || !self.show_vst3_manager {
            return None;
        }
        use crate::video::dsp::{DspState, SlotState};
        use crate::video::native_presenter::{
            NativeOverlayVst3ChainSlot, NativeOverlayVst3Panel, NativeOverlayVst3Slot,
            NativeOverlayVst3SlotState,
        };

        let bridge_state = self.dsp_bridge.state();
        let state_text = match bridge_state {
            DspState::Disabled => "disabled".to_string(),
            DspState::Enabled => "enabled".to_string(),
            DspState::Error(err) => format!("error: {err}"),
        };
        let disabled_reason = if bridge_state == DspState::Disabled {
            self.dsp_bridge.session_disabled_reason()
        } else {
            None
        };
        let sample_rate = self.dsp_bridge.sample_rate();
        let bridge_slots = self.dsp_bridge.slots();
        let display_count = bridge_slots.len().max(self.settings.vst3_plugins.len());
        let plugin_label = |path: &str| -> String {
            std::path::Path::new(path)
                .file_stem()
                .or_else(|| std::path::Path::new(path).file_name())
                .map(|name| name.to_string_lossy().to_string())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| "(unknown)".to_string())
        };
        let mut slots = Vec::with_capacity(display_count);
        for idx in 0..display_count {
            if let Some(slot) = bridge_slots.get(idx) {
                let state = match slot.state {
                    SlotState::Loading => NativeOverlayVst3SlotState::Loading,
                    SlotState::Loaded => NativeOverlayVst3SlotState::Loaded,
                    SlotState::Error => NativeOverlayVst3SlotState::Error,
                };
                let latency_ms = if sample_rate > 0 && slot.latency_samples > 0 {
                    Some(slot.latency_samples as f64 / sample_rate as f64 * 1000.0)
                } else {
                    None
                };
                slots.push(NativeOverlayVst3Slot {
                    idx,
                    path: slot.plugin_path.clone(),
                    name: slot
                        .plugin_name
                        .clone()
                        .unwrap_or_else(|| plugin_label(&slot.plugin_path)),
                    state,
                    bypass: slot.bypass,
                    gui_visible: slot.gui_visible,
                    latency_ms,
                    auto_bypassed_for_latency: slot.auto_bypassed_for_latency,
                    placeholder: false,
                });
            } else if let Some(entry) = self.settings.vst3_plugins.get(idx) {
                slots.push(NativeOverlayVst3Slot {
                    idx,
                    path: entry.path.clone(),
                    name: plugin_label(&entry.path),
                    state: NativeOverlayVst3SlotState::Placeholder,
                    bypass: entry.bypass,
                    gui_visible: !entry.user_hidden,
                    latency_ms: None,
                    auto_bypassed_for_latency: false,
                    placeholder: true,
                });
            }
        }

        let chain_slots = self
            .settings
            .vst3_chain_slots
            .slots
            .iter()
            .enumerate()
            .map(|(idx, slot)| NativeOverlayVst3ChainSlot {
                idx,
                key_label: crate::adjustment::slot_key_label(idx),
                name: slot.as_ref().map(|slot| slot.name.clone()),
                plugin_count: slot.as_ref().map(|slot| slot.plugins.len()).unwrap_or(0),
            })
            .collect();

        Some(NativeOverlayVst3Panel {
            visible: true,
            video_compact: self.settings.vst3_video_compact,
            panel_pos: self.settings.vst3_panel_pos,
            state_text,
            disabled_reason,
            slots,
            chain_slots,
        })
    }

    #[cfg(windows)]
    pub(super) fn poll_native_video_fast_swap(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.native_video_fast_swap_pending.as_ref() else {
            return;
        };
        if !Self::parked_source_swap_poll_owner_matches(
            pending.parked_live_window_id,
            self.native_video_parked_live_input_window_id,
        ) {
            return;
        }
        let target_idx = pending.target_idx;
        let target_path = pending.target_path.clone();
        let source_epoch = pending.source_epoch;
        let started_at = pending.started_at;
        let deadline = pending.deadline;
        if self.fullscreen_idx != Some(target_idx) {
            self.native_video_fast_swap_pending = None;
            return;
        }

        let now = std::time::Instant::now();
        #[derive(Clone, Copy)]
        enum SwapStatus {
            Ready,
            Pending,
            Timeout,
            Error,
            Missing,
        }
        let status = match self.fs_cache.get(&target_idx) {
            Some(FsCacheEntry::Video { player, .. }) if player.path() == &target_path => {
                if player.error().is_some() {
                    SwapStatus::Error
                } else if !player.native_presenter_pending() {
                    SwapStatus::Ready
                } else if now >= deadline {
                    SwapStatus::Timeout
                } else {
                    SwapStatus::Pending
                }
            }
            _ => SwapStatus::Missing,
        };
        match status {
            SwapStatus::Ready => {
                self.native_video_fast_swap_pending = None;
                crate::logger::log(format!(
                    "[native-video] fast video swap ready: idx={target_idx} epoch={source_epoch} elapsed_ms={:.1}",
                    started_at.elapsed().as_secs_f64() * 1000.0
                ));
                ctx.request_repaint();
            }
            SwapStatus::Pending => {
                ctx.request_repaint_after(std::time::Duration::from_millis(33));
            }
            SwapStatus::Timeout => {
                self.native_video_fast_swap_pending = None;
                crate::logger::log(format!(
                    "[native-video] fast video swap timeout: idx={target_idx} epoch={source_epoch} elapsed_ms={:.1}",
                    started_at.elapsed().as_secs_f64() * 1000.0
                ));
                ctx.request_repaint();
            }
            SwapStatus::Error | SwapStatus::Missing => {
                self.native_video_fast_swap_pending = None;
                crate::logger::log(format!(
                    "[native-video] fast video swap ended before ready: idx={target_idx} epoch={source_epoch} status={}",
                    match status {
                        SwapStatus::Error => "error",
                        SwapStatus::Missing => "missing",
                        _ => "unknown",
                    }
                ));
                ctx.request_repaint();
            }
        }
    }

    /// native 動画タイルが実際に描画される borderless presenter HWND のクライアント
    /// 領域サイズを egui points で返す。
    ///
    /// タイル枚数 (= `build_video_tile_state_for` の `max_rows` / `pick_interval`) は、
    /// 描画先と同じ画面サイズを基準に計算しないと「生成枚数 < 敷き詰められる枚数」に
    /// なって画面上部だけ埋まる。presenter はモニター全面を覆う別 HWND なので、
    /// `ctx.content_rect()` (= メイン egui ウィンドウ。別モニター / 別サイズになり得る)
    /// ではなくこの実サイズを使う。HWND 未確定 / 取得失敗時は `None`。
    #[cfg(windows)]
    fn native_video_overlay_size_points(&self, fs_idx: usize) -> Option<egui::Vec2> {
        self.native_video_overlay_geometry_points(fs_idx)
            .map(|(size, _)| size)
    }

    #[cfg(windows)]
    fn native_video_overlay_geometry_points(&self, fs_idx: usize) -> Option<(egui::Vec2, f32)> {
        use windows::Win32::Foundation::{HWND as Win32Hwnd, RECT as Win32Rect};
        use windows::Win32::UI::HiDpi::GetDpiForWindow;
        use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

        let hwnd = match self.fs_cache.get(&fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => player.native_presenter_hwnd(),
            _ => 0,
        };
        if hwnd == 0 {
            return None;
        }
        let win = Win32Hwnd(hwnd as *mut _);
        let mut rc = Win32Rect::default();
        if unsafe { GetClientRect(win, &mut rc) }.is_err() {
            return None;
        }
        let w_px = (rc.right - rc.left).max(0) as f32;
        let h_px = (rc.bottom - rc.top).max(0) as f32;
        if w_px < 1.0 || h_px < 1.0 {
            return None;
        }
        // presenter overlay と同じ `(GetDpiForWindow / 96.0) * ui_scale` で points に戻す。
        let os_ppp = (unsafe { GetDpiForWindow(win) } as f32 / 96.0).max(0.5);
        let ppp = crate::video::native_presenter::effective_overlay_pixels_per_point(
            os_ppp,
            self.settings.ui_scale_factor,
        );
        Some((egui::vec2(w_px / ppp, h_px / ppp), ppp))
    }

    /// タイル状態構築用の画面サイズ。native presenter の実クライアントサイズを優先し、
    /// 取得できない場合のみメインウィンドウの content rect にフォールバックする。
    /// タイル生成系の呼び出し元 (native overlay 経路 / egui fullscreen 経路の両方) は
    /// すべてこの関数を経由すること。
    #[cfg(windows)]
    pub(crate) fn video_tile_layout_size(&self, fs_idx: usize, ctx: &egui::Context) -> egui::Vec2 {
        self.native_video_overlay_size_points(fs_idx)
            .unwrap_or_else(|| ctx.content_rect().size())
    }

    #[cfg(windows)]
    pub(super) fn poll_video_tile_swap(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.video_tile_swap_pending.as_ref() else {
            return;
        };
        if !Self::parked_source_swap_poll_owner_matches(
            pending.parked_live_window_id,
            self.native_video_parked_live_input_window_id,
        ) {
            return;
        }
        let target_idx = pending.target_idx;
        let target_path = pending.target_path.clone();
        let source_epoch = pending.source_epoch;
        let started_at = pending.started_at;
        let deadline = pending.deadline;
        if self.fullscreen_idx != Some(target_idx) {
            self.video_tile_swap_pending = None;
            return;
        }
        let now = std::time::Instant::now();
        enum SwapStatus {
            Ready,
            Pending,
            Timeout,
            Error,
            Missing,
        }
        let status = match self.fs_cache.get(&target_idx) {
            Some(FsCacheEntry::Video { player, .. }) if player.path() == &target_path => {
                if player.error().is_some() {
                    SwapStatus::Error
                } else if player.info().is_some() {
                    SwapStatus::Ready
                } else if now >= deadline {
                    SwapStatus::Timeout
                } else {
                    SwapStatus::Pending
                }
            }
            _ => SwapStatus::Missing,
        };
        match status {
            SwapStatus::Ready => {
                let screen = self.video_tile_layout_size(target_idx, ctx);
                self.video_tile_mode_active = true;
                self.video_tile_state = self.build_video_tile_state_for(target_idx, screen);
                self.video_tile_swap_pending = None;
                self.video_tile_reopen_pending = false;
                self.video_tile_reopen_deadline = None;
                self.sync_native_video_tile_overlay(ctx, target_idx);
                crate::logger::log(format!(
                    "[native-video] fast tile swap ready: idx={target_idx} epoch={source_epoch} elapsed_ms={:.1}",
                    started_at.elapsed().as_secs_f64() * 1000.0
                ));
                ctx.request_repaint();
            }
            SwapStatus::Pending => {
                self.set_native_video_tile_preparing_overlay(target_idx);
                ctx.request_repaint_after(std::time::Duration::from_millis(33));
            }
            SwapStatus::Timeout => {
                self.video_tile_swap_pending = None;
                self.video_tile_state = None;
                self.video_tile_mode_active = true;
                self.video_tile_reopen_pending = true;
                self.video_tile_reopen_deadline = Some(now + std::time::Duration::from_secs(3));
                self.set_native_video_tile_preparing_overlay(target_idx);
                crate::logger::log(format!(
                    "[native-video] fast tile swap timeout: idx={target_idx} epoch={source_epoch} elapsed_ms={:.1}",
                    started_at.elapsed().as_secs_f64() * 1000.0
                ));
                ctx.request_repaint();
            }
            SwapStatus::Error | SwapStatus::Missing => {
                let status_label = match status {
                    SwapStatus::Error => "error",
                    SwapStatus::Missing => "missing",
                    _ => "unknown",
                };
                let error_text = self
                    .fs_cache
                    .get(&target_idx)
                    .and_then(|entry| match entry {
                        FsCacheEntry::Video { player, .. } if player.path() == &target_path => {
                            player.error().map(str::to_owned)
                        }
                        _ => None,
                    });
                self.video_tile_swap_pending = None;
                self.video_tile_state = None;
                // A failed/temporarily missing video open should not implicitly leave S tile mode.
                // During rapid wheel navigation the target can fail to produce metadata for a few
                // frames (or be an unsupported video), but the next wheel tick should still use the
                // tile fast-swap path instead of falling back to normal fullscreen navigation.
                self.video_tile_mode_active = true;
                self.video_tile_reopen_pending = true;
                self.video_tile_reopen_deadline = Some(now + std::time::Duration::from_secs(3));
                if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&target_idx) {
                    player.set_native_tile_overlay(Some(
                        Self::native_video_tile_preparing_overlay_for_path(
                            &target_path,
                            Some(player.prep_progress().snapshot()),
                        ),
                    ));
                }
                crate::logger::log(format!(
                    "[native-video] fast tile swap ended before ready: idx={target_idx} epoch={source_epoch} status={status_label} keep_mode=true error={}",
                    error_text.unwrap_or_default()
                ));
                ctx.request_repaint();
            }
        }
    }

    #[cfg(windows)]
    pub(crate) fn cancel_stale_video_tile_reopen(&mut self, fs_idx: Option<usize>, reason: &str) {
        if self.video_tile_mode_active {
            return;
        }
        let had_pending = self.video_tile_reopen_pending || self.video_tile_swap_pending.is_some();
        self.video_tile_reopen_pending = false;
        self.video_tile_reopen_deadline = None;
        self.video_tile_swap_pending = None;
        if let Some(idx) = fs_idx {
            if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&idx) {
                player.set_native_tile_overlay(None);
            }
        }
        if had_pending {
            crate::logger::log(format!(
                "[video-tile] cancel stale reopen: reason={reason} fs_idx={fs_idx:?}"
            ));
        }
    }

    #[cfg(windows)]
    pub(crate) fn open_video_seek_strip(&mut self, fs_idx: usize) -> bool {
        let view = crate::video::seek_strip_layout::SeekStripView::showing(
            self.settings.video_seek_strip_last_choice,
            self.settings.video_seek_strip_span,
        );
        self.set_video_seek_strip_view(fs_idx, view)
    }

    /// 表示中の 5 値。内容は設定が、表示範囲は App が持ち、**合わせるのはここだけ**。
    #[cfg(windows)]
    pub(crate) fn video_seek_strip_view(&self) -> crate::video::seek_strip_layout::SeekStripView {
        match self.settings.video_seek_strip_state.mode() {
            None => crate::video::seek_strip_layout::SeekStripView::Hidden,
            Some(mode) => crate::video::seek_strip_layout::SeekStripView::showing(
                mode,
                self.settings.video_seek_strip_span,
            ),
        }
    }

    #[cfg(windows)]
    fn ensure_video_seek_strip_session(
        &mut self,
        fs_idx: usize,
        showing: crate::video::seek_strip_layout::SeekStripShowing,
    ) -> bool {
        const FALLBACK_MAX_CELLS: usize = 240;
        let mode = showing.mode;
        let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) else {
            return false;
        };
        let Some(info) = player.info() else {
            return false;
        };
        let context = crate::video::seek_strip::SeekStripOpenContext {
            has_video: player.error().is_none(),
            duration_secs: info.duration_secs,
            tile_mode_open: self.video_tile_mode_active,
            audio_only: self.video_audio_mode == Some(fs_idx),
            hud_dimmed: false,
        };
        let current_surface = if self.video_tile_mode_active {
            crate::video::seek_strip::SeekStripSurface::Tile
        } else {
            crate::video::seek_strip::SeekStripSurface::Neither
        };
        let desired_surface = crate::video::seek_strip::decide_seek_strip_surface(
            current_surface,
            crate::video::seek_strip::SeekStripSurfaceIntent::OpenStrip {
                may_open: crate::video::seek_strip::seek_strip_may_open(context)
                    && player.seek_strip_material_availability().allows_open(),
            },
        );
        if desired_surface != crate::video::seek_strip::SeekStripSurface::Strip {
            return false;
        }
        let path = player.path().clone();
        let audio_stream_index = player.applied_audio_stream_index();
        let default_audio_stream_index = info.default_audio_stream_index;
        let initial_time_secs = player.user_seek_base_secs();
        let duration_secs = info.duration_secs;
        let Some(source_epoch) = player.native_source_epoch() else {
            return false;
        };
        if let VideoSeekStripRuntime::Open(session) = &self.video_seek_strip_runtime
            && session.owner_fs_idx == fs_idx
            && session.items_generation == self.items_generation
            && session.source_epoch == source_epoch
            && session.audio_stream_index == audio_stream_index
            && crate::path_key::eq_keep_drive(&session.video_path, &path)
        {
            return true;
        }
        if matches!(
            self.video_seek_strip_runtime,
            VideoSeekStripRuntime::Open(_)
        ) {
            self.stop_video_seek_strip_session(
                crate::video::seek_strip::SeekStripCloseCause::VideoChanged,
            );
        }
        let min_interval_secs = self.settings.video_seek_strip_min_interval_secs;
        let meta = self.image_metas.get(fs_idx).copied().flatten();
        let completed_analysis = if mode == crate::settings::VideoSeekStripMode::Waveform {
            self.completed_music_analysis_for_seek_strip(fs_idx, &path, audio_stream_index, meta)
        } else {
            None
        };
        let fallback_interval_secs =
            crate::ui_video_tile::pick_interval(duration_secs, FALLBACK_MAX_CELLS);
        let (center, axis, thumbnail_worker, wave_worker) = match mode {
            crate::settings::VideoSeekStripMode::Thumbnails => (
                crate::video::seek_strip::SeekStripCenter::Thumbnails { center_index: 0.0 },
                VideoSeekStripAxisState::Resolving { initial_time_secs },
                Some(
                    crate::video::seek_strip_thumbs::SeekStripThumbnailWorker::spawn(
                        path.clone(),
                        self.settings.video_hw_decode,
                        self.video_tile_cache.clone(),
                        duration_secs,
                        min_interval_secs,
                        fallback_interval_secs,
                    ),
                ),
                None,
            ),
            crate::settings::VideoSeekStripMode::Waveform => (
                crate::video::seek_strip::SeekStripCenter::Waveform {
                    center_time_secs: initial_time_secs,
                },
                VideoSeekStripAxisState::Resolving { initial_time_secs },
                Some(
                    crate::video::seek_strip_thumbs::SeekStripThumbnailWorker::spawn(
                        path.clone(),
                        self.settings.video_hw_decode,
                        self.video_tile_cache.clone(),
                        duration_secs,
                        min_interval_secs,
                        fallback_interval_secs,
                    ),
                ),
                None,
            ),
        };
        let session_id =
            crate::video::seek_strip::SeekStripSessionId(self.video_seek_strip_next_session_id);
        self.video_seek_strip_next_session_id =
            self.video_seek_strip_next_session_id.saturating_add(1);
        self.video_seek_strip_runtime =
            VideoSeekStripRuntime::Open(Box::new(VideoSeekStripSession {
                session_id,
                layout_revision: crate::video::seek_strip::SeekStripLayoutRevision(1),
                items_generation: self.items_generation,
                source_epoch,
                presentation: VideoSeekStripPresentationState::AwaitingFirstPresent,
                owner_fs_idx: fs_idx,
                video_path: path,
                audio_stream_index,
                default_audio_stream_index,
                duration_secs,
                span: showing.span,
                center,
                axis,
                thumbnail_worker,
                wave_worker,
                completed_analysis,
                visible_count: 9,
                last_requested_center: None,
                last_sent_thumbnail_request_id: None,
                wave_raster_size: None,
                last_wave_request: None,
                pending_wave_span: None,
                waveform_span_secs: self.settings.video_seek_strip_waveform_span_secs,
                wave_holdover: None,
                min_interval_secs,
                drag_state: VideoSeekStripDragState::Idle,
                last_follow_recenter_at: None,
                visible_pending_since: None,
                visible_pending_reported: false,
                range_edited_at_save_generation: None,
                #[cfg(feature = "test-script")]
                last_presented_receipt: None,
            }));
        true
    }

    #[cfg(windows)]
    pub(crate) fn close_video_seek_strip(
        &mut self,
        cause: crate::video::seek_strip::SeekStripCloseCause,
    ) -> bool {
        let mut changed = false;
        let strip_locked = self.settings.video_bottom_lock().strip_locked();
        // 固定は「常に見えている」意味なので、利用者が自分で閉じたなら固定も外す。
        // そうしないと次の動画でまた開き、閉じた操作が無視されたように見える。
        if strip_locked && cause.is_user_dismissal() {
            self.settings.set_video_seek_strip_locked(false);
            changed = true;
        }
        if cause.clears_persisted_state(strip_locked)
            && self.settings.video_seek_strip_state != crate::settings::VideoSeekStripState::None
        {
            if let Some(mode) = self.settings.video_seek_strip_state.mode() {
                self.settings.video_seek_strip_last_choice = mode;
            }
            self.settings.video_seek_strip_state = crate::settings::VideoSeekStripState::None;
            changed = true;
        }
        if changed {
            self.settings.save();
        }
        self.stop_video_seek_strip_session(cause) || changed
    }

    #[cfg(windows)]
    fn stop_video_seek_strip_session(
        &mut self,
        cause: crate::video::seek_strip::SeekStripCloseCause,
    ) -> bool {
        if !cause.keeps_viewing_the_same_video() {
            // セッションが開いていなくてもここへ来る (フルスクリーン退出は無条件に呼ぶ)。
            // 下の早期 return より前に手放さないと、動画を見ていないあいだ残ってしまう。
            self.video_seek_strip_wave_holdover = None;
        }
        let desired_surface = crate::video::seek_strip::decide_seek_strip_surface(
            crate::video::seek_strip::SeekStripSurface::Strip,
            crate::video::seek_strip::SeekStripSurfaceIntent::CloseStrip(cause),
        );
        debug_assert_eq!(
            desired_surface,
            crate::video::seek_strip::SeekStripSurface::Neither
        );
        let previous = std::mem::take(&mut self.video_seek_strip_runtime);
        let VideoSeekStripRuntime::Open(mut session) = previous else {
            return false;
        };
        // ホイールで動かしたレンジはここで 1 回だけ書く
        // (`range_edited_at_save_generation` 参照)。resource session が終端する動画切替・
        // fullscreen 終了・利用者の close はこの 1 箇所を通る。mode/span 変更は同じ
        // worker/decoder を保持して layout revision だけを進めるため、この close には入らない。
        // 世代が動いていれば別経路の save が既に書いている。
        if session.range_edited_at_save_generation == Some(crate::settings::save_generation()) {
            self.settings.save();
        }
        if let Some(worker) = session.thumbnail_worker.as_ref() {
            worker.cancel();
        }
        if let Some(worker) = session.wave_worker.take() {
            if cause.keeps_viewing_the_same_video() {
                // **cancel は呼ばない。** cancel は不可逆で、スレッドがそこで終わる。
                // 見えていないあいだ背景の全尺解析だけ止め、解析済みの粗い波形は残す。
                worker.set_background_paused(true);
                self.video_seek_strip_wave_holdover = Some(HeldSeekStripWaveWorker {
                    owner_fs_idx: session.owner_fs_idx,
                    path: session.video_path.clone(),
                    audio_stream_index: session.audio_stream_index,
                    source_epoch: session.source_epoch,
                    items_generation: session.items_generation,
                    worker,
                });
            } else {
                worker.cancel();
            }
        }
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&session.owner_fs_idx) {
            // fast source-swap 後は path が新動画へ変わっていても、同じ output owner から
            // 旧 payload を外す必要がある。別 fs context の同一 path には触れない。
            player.set_native_seek_strip(None);
        }
        // 閉じるのは「埋まらないと諦めた」瞬間なので、ここが一番確実な採取点になる。
        // 待ち時間の閾値に届かないまま閉じられても、未着セルの有無だけは残す。
        crate::logger::log(format!(
            "[video-seek-strip] close: {cause:?} pending_since={:?} pending_reported={} last_sent_request={:?} last_requested_center={:?}",
            session
                .visible_pending_since
                .map(|since| since.elapsed().as_secs_f64()),
            session.visible_pending_reported,
            session.last_sent_thumbnail_request_id,
            session.last_requested_center,
        ));
        true
    }

    #[cfg(windows)]
    pub(crate) fn apply_video_seek_strip_action(
        &mut self,
        fs_idx: usize,
        action: KeyAction,
    ) -> bool {
        debug_assert!(VIDEO_SEEK_STRIP_ACTIONS.contains(&action));
        let strip_available = self
            .fs_cache
            .get(&fs_idx)
            .and_then(|entry| match entry {
                FsCacheEntry::Video { player, .. } => player
                    .info()
                    .map(|info| (info, player.seek_strip_material_availability())),
                _ => None,
            })
            .is_some_and(|(info, availability)| {
                crate::video::seek_strip::video_position_controls_available(info.duration_secs)
                    && availability.allows_open()
            });
        let current = self.video_seek_strip_view();
        // Cycle/toggle/direct-state shortcuts must be the same no-op as the disabled film button
        // and unavailable upward drag. In particular, do not rewrite the remembered state merely
        // because the current video has no usable duration.
        let Some(next) = requested_video_seek_strip_view(
            action,
            current,
            self.settings.video_seek_strip_last_choice,
            self.settings.video_seek_strip_span,
            self.settings.video_seek_strip_cycle,
            strip_available,
        ) else {
            return false;
        };
        self.set_video_seek_strip_view(fs_idx, next)
    }

    #[cfg(windows)]
    pub(crate) fn set_video_seek_strip_view(
        &mut self,
        fs_idx: usize,
        view: crate::video::seek_strip_layout::SeekStripView,
    ) -> bool {
        use crate::video::seek_strip_layout::SeekStripView;

        let previous_state = self.settings.video_seek_strip_state;
        let previous_span = self.settings.video_seek_strip_span;
        let SeekStripView::Showing(showing) = view else {
            self.settings.video_seek_strip_state = crate::settings::VideoSeekStripState::None;
            if previous_state != crate::settings::VideoSeekStripState::None {
                self.settings.save();
            }
            let stopped = self.stop_video_seek_strip_session(
                crate::video::seek_strip::SeekStripCloseCause::Toggle,
            );
            return previous_state != crate::settings::VideoSeekStripState::None || stopped;
        };

        let state = crate::settings::VideoSeekStripState::from_mode(showing.mode);
        let runtime_matches = matches!(
            &self.video_seek_strip_runtime,
            VideoSeekStripRuntime::Open(session)
                if session.owner_fs_idx == fs_idx
                    && session.center.mode() == showing.mode
                    && session.span == showing.span
        );
        let owns_session = matches!(
            &self.video_seek_strip_runtime,
            VideoSeekStripRuntime::Open(session) if session.owner_fs_idx == fs_idx
        );
        // 表示範囲は先に決める。内容の切替が新しい軸やワーカーを作るとき、その時点の
        // 表示範囲で作れるようにするため。
        self.settings.video_seek_strip_span = showing.span;
        let applied = if runtime_matches {
            true
        } else if owns_session {
            let mode_switched = self.set_video_seek_strip_runtime_mode(fs_idx, showing.mode);
            let span_switched = self.set_video_seek_strip_runtime_span(fs_idx, showing.span);
            mode_switched || span_switched
        } else {
            self.ensure_video_seek_strip_session(fs_idx, showing)
        };
        if !applied {
            self.settings.video_seek_strip_span = previous_span;
            return false;
        }

        let last_choice = state.last_choice(self.settings.video_seek_strip_last_choice);
        let settings_changed = previous_state != state
            || previous_span != showing.span
            || self.settings.video_seek_strip_last_choice != last_choice;
        self.settings.video_seek_strip_state = state;
        self.settings.video_seek_strip_last_choice = last_choice;
        if settings_changed {
            self.settings.save();
        }
        settings_changed || !runtime_matches
    }

    #[cfg(windows)]
    fn step_video_seek_strip_ranges(
        &mut self,
        fs_idx: usize,
        steps: &[crate::video::seek_strip::SeekStripRangeStep],
    ) -> bool {
        if steps.is_empty() {
            return false;
        }
        let VideoSeekStripRuntime::Open(session) = &self.video_seek_strip_runtime else {
            return false;
        };
        if session.owner_fs_idx != fs_idx {
            return false;
        }
        let mode = session.center.mode();
        if self.settings.video_seek_strip_state.mode() != Some(mode) {
            return false;
        }
        let current = match mode {
            crate::settings::VideoSeekStripMode::Thumbnails => {
                self.settings.video_seek_strip_min_interval_secs
            }
            crate::settings::VideoSeekStripMode::Waveform => {
                self.settings.video_seek_strip_waveform_span_secs
            }
        };
        let next = steps.iter().copied().fold(current, |value, step| {
            crate::video::seek_strip::step_seek_strip_range(mode, value, step).unwrap_or(value)
        });
        if next.to_bits() == current.to_bits() {
            return false;
        }
        match mode {
            crate::settings::VideoSeekStripMode::Thumbnails => {
                self.settings.video_seek_strip_min_interval_secs = next;
            }
            crate::settings::VideoSeekStripMode::Waveform => {
                self.settings.video_seek_strip_waveform_span_secs = next;
            }
        }
        // ここでは保存せず、変えた時点の save 世代だけを覚える (実測値と理由は
        // `range_edited_at_save_generation` の doc comment)。書くのはセッションを閉じる
        // `stop_video_seek_strip_session` の 1 回だけで、そこまでの正本はメモリ上の
        // `settings` が持つ。終了 / トレイ退避は `persist_window_state_and_flush` の
        // 全体保存が拾う。
        if let VideoSeekStripRuntime::Open(session) = &mut self.video_seek_strip_runtime {
            session.range_edited_at_save_generation = Some(crate::settings::save_generation());
        }
        match mode {
            crate::settings::VideoSeekStripMode::Thumbnails => {
                self.rebuild_video_seek_strip_adopted_list();
            }
            crate::settings::VideoSeekStripMode::Waveform => {
                self.rebuild_video_seek_strip_waveform_span();
            }
        }
        true
    }

    #[cfg(windows)]
    fn set_video_seek_strip_runtime_mode(
        &mut self,
        fs_idx: usize,
        mode: crate::settings::VideoSeekStripMode,
    ) -> bool {
        const FALLBACK_MAX_CELLS: usize = 240;
        let wave_cache = self.video_tile_cache.clone();
        let Some(session) = (match &self.video_seek_strip_runtime {
            VideoSeekStripRuntime::Open(session) if session.owner_fs_idx == fs_idx => Some(session),
            _ => None,
        }) else {
            return false;
        };
        if session.center.mode() == mode {
            return false;
        }
        let current_time = match (&session.center, &session.axis) {
            (
                crate::video::seek_strip::SeekStripCenter::Thumbnails { center_index },
                VideoSeekStripAxisState::Ready(axis),
            ) => axis.time_for_center_index(*center_index),
            (
                crate::video::seek_strip::SeekStripCenter::Thumbnails { .. },
                VideoSeekStripAxisState::Resolving { initial_time_secs },
            ) => Some(*initial_time_secs),
            (crate::video::seek_strip::SeekStripCenter::Waveform { center_time_secs }, _) => {
                Some(*center_time_secs)
            }
        };
        let Some(current_time) = current_time else {
            return false;
        };
        let path = session.video_path.clone();
        let audio_stream_index = session.audio_stream_index;
        let default_audio_stream_index = session.default_audio_stream_index;
        let source_epoch = session.source_epoch;
        let items_generation = session.items_generation;
        let duration_secs = session.duration_secs;
        let need_thumbnail_worker = mode == crate::settings::VideoSeekStripMode::Thumbnails
            && session.thumbnail_worker.is_none()
            && session.presentation != VideoSeekStripPresentationState::Suspended;
        let need_wave_worker = mode == crate::settings::VideoSeekStripMode::Waveform
            && session.wave_worker.is_none()
            && matches!(session.axis, VideoSeekStripAxisState::Ready(_))
            && session.presentation != VideoSeekStripPresentationState::Suspended;

        let new_thumbnail_worker = need_thumbnail_worker.then(|| {
            let fallback_interval_secs =
                crate::ui_video_tile::pick_interval(duration_secs, FALLBACK_MAX_CELLS);
            crate::video::seek_strip_thumbs::SeekStripThumbnailWorker::spawn(
                path.clone(),
                self.settings.video_hw_decode,
                self.video_tile_cache.clone(),
                duration_secs,
                self.settings.video_seek_strip_min_interval_secs,
                fallback_interval_secs,
            )
        });
        let new_wave_worker = if need_wave_worker {
            Some(take_or_spawn_seek_strip_wave_worker(
                &mut self.video_seek_strip_wave_holdover,
                fs_idx,
                &path,
                audio_stream_index,
                default_audio_stream_index,
                source_epoch,
                items_generation,
                wave_cache,
            ))
        } else {
            None
        };
        let completed_analysis = if mode == crate::settings::VideoSeekStripMode::Waveform {
            let meta = self.image_metas.get(fs_idx).copied().flatten();
            self.completed_music_analysis_for_seek_strip(fs_idx, &path, audio_stream_index, meta)
        } else {
            None
        };

        let VideoSeekStripRuntime::Open(session) = &mut self.video_seek_strip_runtime else {
            return false;
        };
        if let Some(worker) = new_thumbnail_worker {
            session.thumbnail_worker = Some(worker);
            session.axis = VideoSeekStripAxisState::Resolving {
                initial_time_secs: current_time,
            };
        }
        if let Some(worker) = new_wave_worker {
            session.wave_worker = Some(worker);
        }
        // **表示しているモードが、背景で走ってよい仕事の持ち主**。波形 worker は要求が
        // 無くても全尺の粗い解析を進めるので、切り替えた側で止めないと不可視のまま
        // 再生とサムネイル生成の I/O・CPU を奪い続ける (R-21)。
        //
        // 破棄ではなく一時停止。長い動画の粗い解析は高価なので、戻ってきたときに
        // 作り直させない。サムネイル側は要求駆動で、要求が止まれば自分で寝るため
        // 対になる操作は要らない (両方の worker loop を読んで確認した)。
        if let Some(worker) = session.wave_worker.as_ref() {
            worker.set_background_paused(
                session.presentation == VideoSeekStripPresentationState::Suspended
                    || wave_background_paused_for_mode(mode),
            );
        }
        match mode {
            crate::settings::VideoSeekStripMode::Thumbnails => match &mut session.axis {
                VideoSeekStripAxisState::Resolving { initial_time_secs } => {
                    *initial_time_secs = current_time;
                    session.center =
                        crate::video::seek_strip::SeekStripCenter::Thumbnails { center_index: 0.0 };
                }
                VideoSeekStripAxisState::Ready(axis) => {
                    let Some(switched) = crate::video::seek_strip::switch_seek_strip_center(
                        session.center,
                        mode,
                        Some(axis),
                    ) else {
                        return false;
                    };
                    session.center = switched;
                }
            },
            crate::settings::VideoSeekStripMode::Waveform => {
                session.center = crate::video::seek_strip::SeekStripCenter::Waveform {
                    center_time_secs: current_time,
                };
                session.completed_analysis = completed_analysis;
            }
        }
        session.last_requested_center = None;
        session.last_sent_thumbnail_request_id = None;
        session.last_wave_request = None;
        session.pending_wave_span = None;
        session.wave_holdover = None;
        session.advance_layout_revision();
        Self::request_video_seek_strip_window(
            session,
            StripThumbnailRequestTrigger::StripRedisplayed,
        );
        true
    }

    /// 表示範囲だけを切り替える。内容 (場面 / 波形) は変えない。
    ///
    /// 全体表示は等間隔の格子を自前で持つので、周辺表示へ戻すときはワーカーの
    /// キーフレーム軸を採り直すところからやり直す (`Resolving` へ戻す)。
    #[cfg(windows)]
    fn set_video_seek_strip_runtime_span(
        &mut self,
        fs_idx: usize,
        span: crate::video::seek_strip_layout::SeekStripSpan,
    ) -> bool {
        use crate::video::seek_strip_layout::SeekStripSpan;
        let VideoSeekStripRuntime::Open(session) = &mut self.video_seek_strip_runtime else {
            return false;
        };
        if session.owner_fs_idx != fs_idx || session.span == span {
            return false;
        }
        let current_time = match (&session.center, &session.axis) {
            (
                crate::video::seek_strip::SeekStripCenter::Thumbnails { center_index },
                VideoSeekStripAxisState::Ready(axis),
            ) => axis.time_for_center_index(*center_index),
            (
                crate::video::seek_strip::SeekStripCenter::Thumbnails { .. },
                VideoSeekStripAxisState::Resolving { initial_time_secs },
            ) => Some(*initial_time_secs),
            (crate::video::seek_strip::SeekStripCenter::Waveform { center_time_secs }, _) => {
                Some(*center_time_secs)
            }
        }
        .unwrap_or(0.0);
        session.span = span;
        session.advance_layout_revision();
        session.drag_state = VideoSeekStripDragState::Idle;
        match span {
            SeekStripSpan::Whole => {
                session.rebuild_whole_axis_if_needed();
                session.pin_whole_center();
            }
            SeekStripSpan::Window => {
                session.waveform_span_secs = self.settings.video_seek_strip_waveform_span_secs;
                session.last_wave_request = None;
                session.pending_wave_span = None;
                match &mut session.center {
                    crate::video::seek_strip::SeekStripCenter::Waveform { center_time_secs } => {
                        *center_time_secs = current_time;
                    }
                    crate::video::seek_strip::SeekStripCenter::Thumbnails { center_index } => {
                        *center_index = 0.0;
                        session.axis = VideoSeekStripAxisState::Resolving {
                            initial_time_secs: current_time,
                        };
                    }
                }
                session.last_requested_center = None;
                session.last_sent_thumbnail_request_id = None;
            }
        }
        Self::request_video_seek_strip_window(
            session,
            StripThumbnailRequestTrigger::StripRedisplayed,
        );
        true
    }

    /// 帯の高さを変える。
    ///
    /// 高さは映像の予約と帯の寸法の両方を動かすので、presenter へは固定バーの状態と
    /// 同じ経路 (`NativeBarLockState`) で送る。全体表示ではセル数も変わるが、その
    /// 作り直しは帯が新しい枚数を報告したときに起きる。
    #[cfg(windows)]
    pub(crate) fn set_video_seek_strip_height(
        &mut self,
        fs_idx: usize,
        height: crate::video::seek_strip_layout::SeekStripHeight,
    ) -> bool {
        if self.settings.video_seek_strip_height == height {
            return false;
        }
        self.settings.video_seek_strip_height = height;
        self.settings.save();
        let chrome = self.native_chrome_snapshot(fs_idx);
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            player.set_native_chrome_snapshot(chrome);
        }
        if let VideoSeekStripRuntime::Open(session) = &mut self.video_seek_strip_runtime
            && session.owner_fs_idx == fs_idx
        {
            session.advance_layout_revision();
        }
        true
    }

    #[cfg(windows)]
    pub(crate) fn set_video_seek_preview_size(
        &mut self,
        fs_idx: usize,
        size: crate::settings::VideoSeekPreviewSize,
    ) -> bool {
        if self.settings.video_seek_preview_size == size {
            return false;
        }
        self.settings.video_seek_preview_size = size;
        self.settings.save();
        let chrome = self.native_chrome_snapshot(fs_idx);
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            player.set_native_chrome_snapshot(chrome);
        }
        true
    }

    /// 全体表示のあいだ、軸と中心を帯の実寸へ追随させる。
    #[cfg(windows)]
    fn sync_video_seek_strip_whole_span(&mut self) -> bool {
        let VideoSeekStripRuntime::Open(session) = &mut self.video_seek_strip_runtime else {
            return false;
        };
        if session.span != crate::video::seek_strip_layout::SeekStripSpan::Whole {
            return false;
        }
        let rebuilt = session.rebuild_whole_axis_if_needed();
        let pinned = session.pin_whole_center();
        if rebuilt || pinned {
            Self::request_video_seek_strip_window(
                session,
                StripThumbnailRequestTrigger::WindowRecalculated,
            );
        }
        rebuilt || pinned
    }

    #[cfg(windows)]
    pub(crate) fn video_seek_strip_is_open(&self) -> bool {
        matches!(
            self.video_seek_strip_runtime,
            VideoSeekStripRuntime::Open(_)
        )
    }

    #[cfg(windows)]
    pub(super) fn remap_video_seek_strip_for_snapshot(
        &mut self,
        old_to_new: &std::collections::HashMap<usize, usize>,
        opened_media_path: Option<&std::path::Path>,
    ) {
        let exact_remap = |old_idx: usize, path: &std::path::Path, source_epoch: u64| {
            old_to_new.get(&old_idx).copied().filter(|&new_idx| {
                opened_media_path.is_some_and(|opened| {
                    crate::path_key::eq_keep_drive(opened, path)
                        && self
                            .fs_cache
                            .get(&new_idx)
                            .is_some_and(|entry| match entry {
                                FsCacheEntry::Video { player, .. } => {
                                    player.native_source_epoch() == Some(source_epoch)
                                        && crate::path_key::eq_keep_drive(player.path(), path)
                                }
                                _ => false,
                            })
                })
            })
        };

        let session_survivor = match &self.video_seek_strip_runtime {
            VideoSeekStripRuntime::Open(session) => exact_remap(
                session.owner_fs_idx,
                &session.video_path,
                session.source_epoch,
            ),
            VideoSeekStripRuntime::Closed => None,
        };
        let holdover_survivor = self
            .video_seek_strip_wave_holdover
            .as_ref()
            .and_then(|held| exact_remap(held.owner_fs_idx, &held.path, held.source_epoch));

        if let Some(new_idx) = session_survivor {
            if let VideoSeekStripRuntime::Open(session) = &mut self.video_seek_strip_runtime {
                session.owner_fs_idx = new_idx;
                session.items_generation = self.items_generation;
            }
        } else if matches!(
            self.video_seek_strip_runtime,
            VideoSeekStripRuntime::Open(_)
        ) {
            self.stop_video_seek_strip_session(
                crate::video::seek_strip::SeekStripCloseCause::VideoChanged,
            );
        }

        if let Some(new_idx) = holdover_survivor {
            if let Some(held) = self.video_seek_strip_wave_holdover.as_mut() {
                held.owner_fs_idx = new_idx;
                held.items_generation = self.items_generation;
            }
        } else {
            self.video_seek_strip_wave_holdover = None;
        }
    }

    #[cfg(windows)]
    fn recenter_video_seek_strip_for_absolute_seek(
        &mut self,
        fs_idx: usize,
        target_secs: f64,
    ) -> bool {
        if !target_secs.is_finite() {
            return false;
        }
        let VideoSeekStripRuntime::Open(session) = &mut self.video_seek_strip_runtime else {
            return false;
        };
        if session.owner_fs_idx != fs_idx {
            return false;
        }

        match session.center {
            crate::video::seek_strip::SeekStripCenter::Waveform { .. } => {
                session.center = crate::video::seek_strip::SeekStripCenter::Waveform {
                    center_time_secs: target_secs.clamp(0.0, session.duration_secs),
                };
            }
            crate::video::seek_strip::SeekStripCenter::Thumbnails { .. } => {
                match &mut session.axis {
                    VideoSeekStripAxisState::Resolving { initial_time_secs } => {
                        *initial_time_secs = target_secs;
                    }
                    VideoSeekStripAxisState::Ready(axis) => {
                        let Some(center_index) = axis.center_index_for_time(target_secs) else {
                            return false;
                        };
                        session.center =
                            crate::video::seek_strip::SeekStripCenter::Thumbnails { center_index };
                    }
                }
            }
        }
        Self::request_video_seek_strip_window(
            session,
            StripThumbnailRequestTrigger::UserInteraction,
        );
        session.drag_state = VideoSeekStripDragState::Idle;
        session.last_follow_recenter_at = Some(std::time::Instant::now());
        true
    }

    #[cfg(windows)]
    fn request_video_seek_strip_window(
        session: &mut VideoSeekStripSession,
        request_trigger: crate::video::seek_strip_thumbs::StripThumbnailRequestTrigger,
    ) {
        if session.presentation == VideoSeekStripPresentationState::Suspended {
            return;
        }
        match session.center {
            crate::video::seek_strip::SeekStripCenter::Thumbnails { center_index } => {
                let VideoSeekStripAxisState::Ready(axis) = &session.axis else {
                    return;
                };
                let Some(worker) = session.thumbnail_worker.as_ref() else {
                    return;
                };
                let previous = session.last_requested_center;
                let visible = session.visible_count.max(1);
                let (trigger_lookahead, request_lookahead) = match previous {
                    Some(previous) if center_index > previous => (
                        crate::video::seek_strip::StripLookahead::new(0, visible / 2),
                        crate::video::seek_strip::StripLookahead::new(0, visible),
                    ),
                    Some(previous) if center_index < previous => (
                        crate::video::seek_strip::StripLookahead::new(visible / 2, 0),
                        crate::video::seek_strip::StripLookahead::new(visible, 0),
                    ),
                    _ => {
                        let balanced = crate::video::seek_strip::StripLookahead::new(
                            visible / 2,
                            visible - visible / 2,
                        );
                        (balanced, balanced)
                    }
                };
                let trigger = crate::video::seek_strip::compute_strip_window(
                    center_index,
                    visible,
                    trigger_lookahead,
                    axis.cell_count(),
                    None,
                );
                let trigger_targets: Vec<f64> = trigger
                    .ready
                    .as_ref()
                    .map(|range| {
                        (range.start()..=range.end())
                            .filter_map(|index| axis.cell(index))
                            .collect()
                    })
                    .unwrap_or_default();
                let request_spec = crate::video::seek_strip_thumbs::StripWindowSpec::new(
                    center_index,
                    visible,
                    request_lookahead,
                );
                let trigger_cells_missing = worker.any_cell_unsettled(
                    axis,
                    request_spec,
                    &trigger_targets,
                    request_trigger,
                );
                if !crate::video::seek_strip::should_request_strip_window(
                    trigger_cells_missing,
                    session.last_sent_thumbnail_request_id,
                    worker.last_finished_request_id(),
                ) {
                    session.last_requested_center = Some(center_index);
                    return;
                }
                if let Ok(request_id) = worker.request(
                    std::sync::Arc::clone(axis),
                    center_index,
                    visible,
                    request_lookahead,
                    request_trigger,
                ) {
                    session.last_sent_thumbnail_request_id = Some(request_id);
                }
                session.last_requested_center = Some(center_index);
            }
            crate::video::seek_strip::SeekStripCenter::Waveform { center_time_secs } => {
                let Some((visible_pixel_width, pixel_height)) = session.wave_raster_size else {
                    return;
                };
                let Some(worker) = session.wave_worker.as_ref() else {
                    return;
                };
                worker.prioritize_coarse_center(center_time_secs);
                let snapshot = worker.snapshot();
                if let (Some(pending), Some(raster)) =
                    (session.pending_wave_span, snapshot.raster.as_ref())
                    && pending.matches_window(raster.window_start_secs, raster.window_end_secs)
                {
                    session.pending_wave_span = None;
                }
                if matches!(
                    snapshot.status,
                    crate::video::seek_strip_wave::WaveWorkerStatus::NoAudioTrack
                        | crate::video::seek_strip_wave::WaveWorkerStatus::Failed(_)
                        | crate::video::seek_strip_wave::WaveWorkerStatus::ThreadSpawnFailed(_)
                        | crate::video::seek_strip_wave::WaveWorkerStatus::Cancelled
                ) {
                    return;
                }
                let displayed = snapshot
                    .raster
                    .as_ref()
                    .filter(|raster| {
                        let width = raster.width as usize;
                        raster.height as usize == pixel_height
                            && width
                                >= crate::video::seek_strip_wave::effective_visible_pixel_width(
                                    visible_pixel_width,
                                )
                    })
                    .map(|raster| crate::video::seek_strip_wave::WaveSpan {
                        start_secs: raster.window_start_secs,
                        end_secs: raster.window_end_secs,
                    });
                let Some(request) = crate::video::seek_strip_wave::decide_waveform_span_request(
                    center_time_secs,
                    session.waveform_span_secs,
                    displayed,
                    session.pending_wave_span,
                ) else {
                    return;
                };
                let pixel_width =
                    request.pixel_width(visible_pixel_width, session.waveform_span_secs);
                let Some(signature) = crate::video::seek_strip_wave::WaveRequestSignature::new(
                    request.span.center_secs(),
                    session.duration_secs,
                    request.span.duration_secs(),
                    session.waveform_span_secs,
                    pixel_width,
                    pixel_height,
                ) else {
                    return;
                };
                if session.last_wave_request == Some(signature) {
                    return;
                }
                if worker
                    .request(signature, session.completed_analysis.clone())
                    .is_some()
                {
                    session.last_wave_request = Some(signature);
                    session.pending_wave_span = Some(request.span);
                }
            }
        }
    }

    #[cfg(windows)]
    pub(crate) fn rebuild_video_seek_strip_adopted_list(&mut self) {
        let VideoSeekStripRuntime::Open(session) = &mut self.video_seek_strip_runtime else {
            return;
        };
        // 全体表示は等間隔の格子を使うので、最小間隔の設定は効かない。設定が変わって
        // いても `min_interval_secs` は据え置き、周辺表示へ戻ったときに作り直す。
        if session.span == crate::video::seek_strip_layout::SeekStripSpan::Whole {
            return;
        }
        let new_minimum = self.settings.video_seek_strip_min_interval_secs;
        if session.min_interval_secs.to_bits() == new_minimum.to_bits() {
            return;
        }
        let VideoSeekStripAxisState::Ready(axis) = &session.axis else {
            return;
        };
        session.min_interval_secs = new_minimum;
        let current_time = match session.center {
            crate::video::seek_strip::SeekStripCenter::Thumbnails { center_index } => {
                axis.time_for_center_index(center_index)
            }
            crate::video::seek_strip::SeekStripCenter::Waveform { .. } => None,
        };
        let rebuilt = std::sync::Arc::new(axis.with_minimum_gap(new_minimum));
        if let Some(current_time) = current_time
            && let Some(center_index) = rebuilt.center_index_for_time(current_time)
        {
            session.center = crate::video::seek_strip::SeekStripCenter::Thumbnails { center_index };
        }
        session.axis = VideoSeekStripAxisState::Ready(rebuilt);
        session.advance_layout_revision();
        session.last_requested_center = None;
        session.last_sent_thumbnail_request_id = None;
        if matches!(
            session.center,
            crate::video::seek_strip::SeekStripCenter::Thumbnails { .. }
        ) {
            Self::request_video_seek_strip_window(
                session,
                StripThumbnailRequestTrigger::UserInteraction,
            );
        }
    }

    #[cfg(windows)]
    pub(crate) fn rebuild_video_seek_strip_waveform_span(&mut self) {
        let VideoSeekStripRuntime::Open(session) = &mut self.video_seek_strip_runtime else {
            return;
        };
        // 全体表示の 1 画面の範囲は尺そのもの (`pin_whole_center` が所有する)。
        if session.span == crate::video::seek_strip_layout::SeekStripSpan::Whole {
            return;
        }
        let new_span_secs = self.settings.video_seek_strip_waveform_span_secs;
        if session.waveform_span_secs.to_bits() == new_span_secs.to_bits() {
            return;
        }
        session.waveform_span_secs = new_span_secs;
        session.advance_layout_revision();
        session.last_wave_request = None;
        session.pending_wave_span = None;
        if !matches!(
            session.center,
            crate::video::seek_strip::SeekStripCenter::Waveform { .. }
        ) {
            return;
        }

        // The worker owns the decoder and its coarse-analysis cache. A range preference changes
        // only the request signature; replacing the worker here recreated the decoder on every
        // wheel step. The old raster remains a display holdover until this worker publishes the
        // first raster for the new signature.
        Self::request_video_seek_strip_window(
            session,
            StripThumbnailRequestTrigger::UserInteraction,
        );
    }

    #[cfg(windows)]
    fn follow_video_seek_strip_playhead(&mut self, fs_idx: usize) -> bool {
        let Some((playing, playhead_time_secs)) =
            self.fs_cache.get(&fs_idx).and_then(|entry| match entry {
                FsCacheEntry::Video { player, .. } => {
                    Some((player.is_playing(), player.position()))
                }
                _ => None,
            })
        else {
            return false;
        };
        let VideoSeekStripRuntime::Open(session) = &mut self.video_seek_strip_runtime else {
            return false;
        };
        if session.owner_fs_idx != fs_idx {
            return false;
        }
        // 全体表示では帯が動かない。動くのは赤線で、その位置は再生位置から毎フレーム
        // 導出される。ここで中心を動かすと、固定しているはずの中身が流れ出す。
        if session.span == crate::video::seek_strip_layout::SeekStripSpan::Whole {
            return false;
        }
        let current_time_secs = match (&session.center, &session.axis) {
            (
                crate::video::seek_strip::SeekStripCenter::Thumbnails { center_index },
                VideoSeekStripAxisState::Ready(axis),
            ) => axis.time_for_center_index(*center_index),
            (
                crate::video::seek_strip::SeekStripCenter::Thumbnails { .. },
                VideoSeekStripAxisState::Resolving { initial_time_secs },
            ) => Some(*initial_time_secs),
            (crate::video::seek_strip::SeekStripCenter::Waveform { center_time_secs }, _) => {
                Some(*center_time_secs)
            }
        };
        let now = std::time::Instant::now();
        let Some(target_secs) = crate::video::seek_strip::decide_follow_playhead_recenter(
            crate::video::seek_strip::SeekStripFollowContext {
                playing,
                drag_active: matches!(session.drag_state, VideoSeekStripDragState::Dragging),
                elapsed_since_recenter: session
                    .last_follow_recenter_at
                    .map(|last| now.saturating_duration_since(last)),
                current_time_secs,
                playhead_time_secs,
            },
        ) else {
            return false;
        };
        let target_secs = target_secs.clamp(0.0, session.duration_secs);
        match &mut session.center {
            crate::video::seek_strip::SeekStripCenter::Waveform { center_time_secs } => {
                *center_time_secs = target_secs;
            }
            crate::video::seek_strip::SeekStripCenter::Thumbnails { center_index } => {
                match &mut session.axis {
                    VideoSeekStripAxisState::Ready(axis) => {
                        let Some(next_center) = axis.center_index_for_time(target_secs) else {
                            return false;
                        };
                        *center_index = next_center;
                    }
                    VideoSeekStripAxisState::Resolving { initial_time_secs } => {
                        *initial_time_secs = target_secs;
                    }
                }
            }
        }
        session.last_follow_recenter_at = Some(now);
        Self::request_video_seek_strip_window(
            session,
            StripThumbnailRequestTrigger::WindowRecalculated,
        );
        true
    }

    /// 可視セルが Pending のまま埋まらない状態を一度だけ報告する。
    ///
    /// 閾値を過ぎても埋まらなければ、どのセルがどの状態で止まっているかを 1 行出す。埋まれば
    /// 状態を消すので、通常の読み込み中には何も出ない。再現しない「セルが黒いまま」の報告に
    /// 対して、次に起きたときの証拠を残すのが目的。
    #[cfg(windows)]
    fn note_seek_strip_visible_pending(
        session: &mut VideoSeekStripSession,
        visible_cells_pending: bool,
        worker_status: Option<&crate::video::seek_strip_thumbs::StripThumbnailWorkerStatus>,
        pending_cells: &[(usize, Option<f64>)],
        settled_cell_count: usize,
    ) -> Option<String> {
        // 3 秒。実測では 1 セルの生成が 100ms 未満なので、3 秒残っている時点で異常。
        // 12 秒にしていたら、利用者が 12.3 秒でストリップを閉じて **0.3 秒差で出なかった**
        // (2026-08-27)。観測窓は「人が見ている時間」より短くないと証拠が取れない。
        const STALL_AFTER: std::time::Duration = std::time::Duration::from_secs(3);
        if !visible_cells_pending {
            session.visible_pending_since = None;
            session.visible_pending_reported = false;
            return None;
        }
        let started = *session
            .visible_pending_since
            .get_or_insert_with(std::time::Instant::now);
        if session.visible_pending_reported || started.elapsed() < STALL_AFTER {
            return None;
        }
        session.visible_pending_reported = true;
        // どちらの側が落としたのかを 1 行で決められるように、**app が要求したと思っている範囲**と
        // **worker に実際に届いている数**を並べて出す。要求台帳を配達台帳として使っていないかが
        // ここで分かる。
        let pending_list = pending_cells
            .iter()
            .map(|(index, target_secs)| match target_secs {
                Some(secs) => format!("{index}@{secs:.2}s"),
                None => format!("{index}@?"),
            })
            .collect::<Vec<_>>()
            .join(",");
        Some(format!(
            "[video-seek-strip] visible cells still pending after {:.1}s: path={} center={:?} axis={} worker_status={:?} settled_cells={settled_cell_count} pending=[{pending_list}] last_sent_request={:?} last_requested_center={:?}",
            started.elapsed().as_secs_f64(),
            session.video_path.display(),
            session.center,
            match &session.axis {
                VideoSeekStripAxisState::Resolving { .. } => "resolving".to_string(),
                VideoSeekStripAxisState::Ready(axis) =>
                    format!("ready/{} cells", axis.cell_count()),
            },
            worker_status,
            session.last_sent_thumbnail_request_id,
            session.last_requested_center,
        ))
    }

    #[cfg(windows)]
    fn ensure_visible_video_seek_strip_workers(&mut self, fs_idx: usize) {
        const FALLBACK_MAX_CELLS: usize = 240;
        let Some((
            session_id,
            mode,
            path,
            audio_stream_index,
            default_audio_stream_index,
            source_epoch,
            items_generation,
            duration_secs,
            min_interval_secs,
            need_thumbnail,
            need_wave,
        )) = (match &self.video_seek_strip_runtime {
            VideoSeekStripRuntime::Open(session)
                if session.owner_fs_idx == fs_idx
                    && session.presentation != VideoSeekStripPresentationState::Suspended =>
            {
                Some((
                    session.session_id,
                    session.center.mode(),
                    session.video_path.clone(),
                    session.audio_stream_index,
                    session.default_audio_stream_index,
                    session.source_epoch,
                    session.items_generation,
                    session.duration_secs,
                    session.min_interval_secs,
                    session.thumbnail_worker.is_none(),
                    session.wave_worker.is_none()
                        && matches!(session.axis, VideoSeekStripAxisState::Ready(_))
                        && session.center.mode() == crate::settings::VideoSeekStripMode::Waveform,
                ))
            }
            _ => None,
        })
        else {
            return;
        };
        let new_thumbnail = need_thumbnail.then(|| {
            crate::video::seek_strip_thumbs::SeekStripThumbnailWorker::spawn(
                path.clone(),
                self.settings.video_hw_decode,
                self.video_tile_cache.clone(),
                duration_secs,
                min_interval_secs,
                crate::ui_video_tile::pick_interval(duration_secs, FALLBACK_MAX_CELLS),
            )
        });
        let new_wave = if need_wave {
            Some(take_or_spawn_seek_strip_wave_worker(
                &mut self.video_seek_strip_wave_holdover,
                fs_idx,
                &path,
                audio_stream_index,
                default_audio_stream_index,
                source_epoch,
                items_generation,
                self.video_tile_cache.clone(),
            ))
        } else {
            None
        };
        if let VideoSeekStripRuntime::Open(session) = &mut self.video_seek_strip_runtime
            && session.session_id == session_id
            && session.presentation != VideoSeekStripPresentationState::Suspended
        {
            if let Some(worker) = new_thumbnail {
                session.thumbnail_worker = Some(worker);
            }
            if let Some(worker) = new_wave {
                worker.set_background_paused(wave_background_paused_for_mode(mode));
                session.wave_worker = Some(worker);
            }
        }
    }

    #[cfg(windows)]
    fn discard_stale_video_seek_strip_wave_holdover(
        &mut self,
        current_fs_idx: usize,
        current_path: Option<&std::path::Path>,
        current_audio_stream_index: Option<usize>,
        current_source_epoch: Option<u64>,
    ) {
        if let Some(held) = self.video_seek_strip_wave_holdover.as_ref()
            && !held_seek_strip_wave_worker_matches_current(
                held,
                current_fs_idx,
                current_path,
                current_audio_stream_index,
                current_source_epoch,
                self.items_generation,
            )
        {
            self.video_seek_strip_wave_holdover = None;
        }
    }

    #[cfg(windows)]
    pub(crate) fn sync_native_video_seek_strip(&mut self, ctx: &egui::Context, fs_idx: usize) {
        let wave_cache = self.video_tile_cache.clone();
        let current_path = self.fs_cache.get(&fs_idx).and_then(|entry| match entry {
            FsCacheEntry::Video { player, .. } if player.error().is_none() => {
                Some(player.path().clone())
            }
            _ => None,
        });
        let current_source_epoch = self.fs_cache.get(&fs_idx).and_then(|entry| match entry {
            FsCacheEntry::Video { player, .. } => player.native_source_epoch(),
            _ => None,
        });
        let current_audio_stream_index = self.fs_cache.get(&fs_idx).and_then(|entry| match entry {
            FsCacheEntry::Video { player, .. } => player.applied_audio_stream_index(),
            _ => None,
        });
        // 見ている動画が変わった / 動画を見ていない。close だけに任せると、ストリップを
        // 閉じたまま次の動画へ移った経路で持ち越しが残る。
        self.discard_stale_video_seek_strip_wave_holdover(
            fs_idx,
            current_path.as_deref(),
            current_audio_stream_index,
            current_source_epoch,
        );
        if self.video_tile_mode_active {
            self.close_video_seek_strip(
                crate::video::seek_strip::SeekStripCloseCause::TileModeOpened,
            );
            return;
        }
        if self.video_audio_mode == Some(fs_idx) || current_path.is_none() {
            self.stop_video_seek_strip_session(
                crate::video::seek_strip::SeekStripCloseCause::VideoChanged,
            );
            return;
        }
        let crate::video::seek_strip_layout::SeekStripView::Showing(showing) =
            self.video_seek_strip_view()
        else {
            self.stop_video_seek_strip_session(
                crate::video::seek_strip::SeekStripCloseCause::Toggle,
            );
            return;
        };
        let session_matches = matches!(
            (&self.video_seek_strip_runtime, current_path.as_ref()),
            (VideoSeekStripRuntime::Open(session), Some(path))
                if session.owner_fs_idx == fs_idx
                    && session.items_generation == self.items_generation
                    && session.source_epoch == current_source_epoch.unwrap_or(u64::MAX)
                    && session.audio_stream_index == current_audio_stream_index
                    && crate::path_key::eq_keep_drive(&session.video_path, path)
        );
        if !session_matches && !self.ensure_video_seek_strip_session(fs_idx, showing) {
            return;
        }
        self.set_video_seek_strip_runtime_mode(fs_idx, showing.mode);
        self.set_video_seek_strip_runtime_span(fs_idx, showing.span);

        if matches!(
            self.video_seek_strip_runtime,
            VideoSeekStripRuntime::Open(ref session)
                if session.presentation == VideoSeekStripPresentationState::Suspended
        ) {
            // Canonical settings above still update the retained resource, but hidden chrome does
            // not advance requests, poll workers, clone snapshots or schedule repaint work.
            return;
        }

        self.ensure_visible_video_seek_strip_workers(fs_idx);

        self.follow_video_seek_strip_playhead(fs_idx);
        self.rebuild_video_seek_strip_adopted_list();
        self.sync_video_seek_strip_whole_span();
        if let VideoSeekStripRuntime::Open(session) = &mut self.video_seek_strip_runtime
            && matches!(
                session.center,
                crate::video::seek_strip::SeekStripCenter::Waveform { .. }
            )
        {
            // Poll the waveform transition even while paused. A visible-width first paint stays
            // published while a wider retained raster is scheduled when this range has one.
            Self::request_video_seek_strip_window(
                session,
                StripThumbnailRequestTrigger::DeliveryRecovery,
            );
        }
        let thumbnail_range_value_secs = self.settings.video_seek_strip_min_interval_secs;
        let waveform_range_value_secs = self.settings.video_seek_strip_waveform_span_secs;
        // 全体表示のセル幅は、並べるサムネイルと同じ縦横比から決める。ストリップの抽出は
        // 復号した寸法をそのまま縮めるので、動画が申告する幅と高さの比で一致する。
        let video_cell_aspect = self
            .fs_cache
            .get(&fs_idx)
            .and_then(|entry| match entry {
                FsCacheEntry::Video { player, .. } => player.info(),
                _ => None,
            })
            .and_then(|info| {
                (info.width > 0 && info.height > 0).then(|| info.width as f32 / info.height as f32)
            });
        let mut axis_failure = None;
        let mut axis_unavailable = None;
        let mut stall_report: Option<String> = None;
        let mut axis_became_available = false;
        let mut request_repaint = false;
        let overlay = match &mut self.video_seek_strip_runtime {
            VideoSeekStripRuntime::Closed => None,
            VideoSeekStripRuntime::Open(session) => {
                let thumbnail_snapshot = session
                    .thumbnail_worker
                    .as_ref()
                    .map(|worker| worker.snapshot());
                if let VideoSeekStripAxisState::Resolving { initial_time_secs } = &session.axis
                    && let Some(snapshot) = thumbnail_snapshot.as_ref()
                {
                    match &snapshot.axis {
                        crate::video::seek_strip_thumbs::StripAxisResolution::Ready(axis) => {
                            axis_became_available = true;
                            if matches!(
                                session.center,
                                crate::video::seek_strip::SeekStripCenter::Thumbnails { .. }
                            ) {
                                let center_index = axis
                                    .center_index_for_time(*initial_time_secs)
                                    .unwrap_or_default();
                                session.center =
                                    crate::video::seek_strip::SeekStripCenter::Thumbnails {
                                        center_index,
                                    };
                            }
                            session.axis =
                                VideoSeekStripAxisState::Ready(std::sync::Arc::clone(axis));
                            if matches!(
                                session.center,
                                crate::video::seek_strip::SeekStripCenter::Waveform { .. }
                            ) && session.wave_worker.is_none()
                            {
                                session.wave_worker = Some(take_or_spawn_seek_strip_wave_worker(
                                    &mut self.video_seek_strip_wave_holdover,
                                    session.owner_fs_idx,
                                    &session.video_path,
                                    session.audio_stream_index,
                                    session.default_audio_stream_index,
                                    session.source_epoch,
                                    session.items_generation,
                                    wave_cache.clone(),
                                ));
                            }
                            Self::request_video_seek_strip_window(
                                session,
                                StripThumbnailRequestTrigger::WindowRecalculated,
                            );
                        }
                        crate::video::seek_strip_thumbs::StripAxisResolution::Unavailable(
                            reason,
                        ) => {
                            axis_unavailable = Some(*reason);
                        }
                        crate::video::seek_strip_thumbs::StripAxisResolution::Failed(error) => {
                            axis_failure = Some(error.clone());
                        }
                        crate::video::seek_strip_thumbs::StripAxisResolution::Resolving => {}
                    }
                }
                let mut visible_cells_pending = false;
                let mut pending_cell_report: Vec<(usize, Option<f64>)> = Vec::new();
                let mut thumbnail_notice = None;
                let mut wave_image = None;
                let mut wave_notice = None;
                let mut waveform_span_secs = session.waveform_span_secs;
                let range_value_secs = match session.center.mode() {
                    crate::settings::VideoSeekStripMode::Thumbnails => thumbnail_range_value_secs,
                    crate::settings::VideoSeekStripMode::Waveform => waveform_range_value_secs,
                };
                let (cell_count, cells) = match session.center {
                    crate::video::seek_strip::SeekStripCenter::Thumbnails { center_index } => {
                        if let VideoSeekStripAxisState::Ready(axis) = &session.axis {
                            let display_scope = thumbnail_snapshot
                                .as_ref()
                                .map(|snapshot| snapshot.display_scope())
                                .unwrap_or(
                                    crate::video::seek_strip_thumbs::StripThumbnailDisplayScope::Cells,
                                );
                            if display_scope
                                == crate::video::seek_strip_thumbs::StripThumbnailDisplayScope::StripUnavailable
                            {
                                thumbnail_notice = Some(
                                    crate::video::native_presenter::NativeOverlaySeekStripThumbnailNotice::Unavailable,
                                );
                                (axis.cell_count(), Vec::new())
                            } else {
                                let visible = crate::video::seek_strip::compute_strip_window(
                                    center_index,
                                    session.visible_count,
                                    crate::video::seek_strip::StripLookahead::default(),
                                    axis.cell_count(),
                                    None,
                                );
                                let mut cells = Vec::new();
                                if let Some(range) = visible.ready {
                                    for index in range.start()..=range.end() {
                                        let target_secs = axis.cell(index);
                                        let outcome = thumbnail_snapshot
                                            .as_ref()
                                            .and_then(|snapshot| target_secs.and_then(|target| {
                                                snapshot.outcome_for_secs(target)
                                            }));
                                        let retry_state = thumbnail_snapshot
                                            .as_ref()
                                            .and_then(|snapshot| {
                                                target_secs.and_then(|target| {
                                                    snapshot.retry_state_for_secs(target)
                                                })
                                            });
                                        let latest_failure = thumbnail_snapshot
                                            .as_ref()
                                            .and_then(|snapshot| {
                                                snapshot.latest_failure_for_index(index)
                                            });
                                        let content = match crate::video::seek_strip_thumbs::decide_strip_thumbnail_cell_state(
                                            outcome,
                                            retry_state,
                                            latest_failure,
                                        ) {
                                            crate::video::seek_strip_thumbs::StripThumbnailCellState::Pending => {
                                                visible_cells_pending = true;
                                                pending_cell_report.push((index, target_secs));
                                                crate::video::native_presenter::NativeOverlaySeekStripCellContent::Pending
                                            }
                                            crate::video::seek_strip_thumbs::StripThumbnailCellState::Ready(thumbnail) => {
                                                crate::video::native_presenter::NativeOverlaySeekStripCellContent::Ready(
                                                    crate::video::native_presenter::NativeOverlayTileThumbnail {
                                                        target_secs: thumbnail.target_secs,
                                                        width: thumbnail.width,
                                                        height: thumbnail.height,
                                                        rgba: std::sync::Arc::clone(&thumbnail.rgba),
                                                    },
                                                )
                                            }
                                            crate::video::seek_strip_thumbs::StripThumbnailCellState::RetryPending(retry_state) => {
                                                if retry_state.keeps_repainting() {
                                                    visible_cells_pending = true;
                                                }
                                                crate::video::native_presenter::NativeOverlaySeekStripCellContent::RetryPending {
                                                    reason: retry_state.user_label(),
                                                }
                                            }
                                            crate::video::seek_strip_thumbs::StripThumbnailCellState::Failed(failure) => {
                                                crate::video::native_presenter::NativeOverlaySeekStripCellContent::Failed {
                                                    reason: failure.user_label(),
                                                }
                                            }
                                        };
                                        cells.push(
                                            crate::video::native_presenter::NativeOverlaySeekStripCell {
                                                index,
                                                content,
                                            },
                                        );
                                    }
                                }
                                (axis.cell_count(), cells)
                            }
                        } else {
                            visible_cells_pending = true;
                            (0, Vec::new())
                        }
                    }
                    crate::video::seek_strip::SeekStripCenter::Waveform { .. } => {
                        if let Some(snapshot) =
                            session.wave_worker.as_ref().map(|worker| worker.snapshot())
                        {
                            visible_cells_pending = matches!(
                                &snapshot.status,
                                crate::video::seek_strip_wave::WaveWorkerStatus::Working
                            );
                            wave_notice = match &snapshot.status {
                                crate::video::seek_strip_wave::WaveWorkerStatus::NoAudioTrack => {
                                    Some(crate::video::native_presenter::NativeOverlaySeekStripWaveNotice::NoAudioTrack)
                                }
                                crate::video::seek_strip_wave::WaveWorkerStatus::Failed(_)
                                | crate::video::seek_strip_wave::WaveWorkerStatus::ThreadSpawnFailed(_) => {
                                    Some(crate::video::native_presenter::NativeOverlaySeekStripWaveNotice::Failed)
                                }
                                _ => None,
                            };
                            if snapshot.raster.is_some() {
                                session.wave_holdover = None;
                            }
                            let displayed_raster =
                                snapshot.raster.or_else(|| session.wave_holdover.clone());
                            if let Some(raster) = displayed_raster {
                                waveform_span_secs = raster.visible_span_secs;
                                wave_image = Some(
                                crate::video::native_presenter::NativeOverlaySeekStripWaveImage {
                                    revision: raster.revision,
                                    window_start_secs: raster.window_start_secs,
                                    window_end_secs: raster.window_end_secs,
                                    bin_secs: raster.bin_secs,
                                    width: raster.width,
                                    height: raster.height,
                                    rgba: std::sync::Arc::clone(&raster.rgba),
                                },
                                );
                            }
                        }
                        (0, Vec::new())
                    }
                };
                request_repaint = crate::video::seek_strip::seek_strip_needs_repaint(
                    crate::video::seek_strip::SeekStripRepaintContext {
                        visible_cells_pending,
                        drag_active: matches!(
                            session.drag_state,
                            VideoSeekStripDragState::Dragging
                        ),
                    },
                );
                stall_report = Self::note_seek_strip_visible_pending(
                    session,
                    visible_cells_pending,
                    thumbnail_snapshot.as_ref().map(|snapshot| &snapshot.status),
                    &pending_cell_report,
                    thumbnail_snapshot
                        .as_ref()
                        .map_or(0, |snapshot| snapshot.cells.len()),
                );
                Some(crate::video::native_presenter::NativeOverlaySeekStrip {
                    stamp: session.render_stamp(),
                    center: session.center,
                    span: session.span,
                    cell_aspect: video_cell_aspect,
                    axis: match &session.axis {
                        VideoSeekStripAxisState::Resolving { .. } => {
                            crate::video::native_presenter::NativeOverlaySeekStripAxis::Resolving
                        }
                        VideoSeekStripAxisState::Ready(axis) => {
                            crate::video::native_presenter::NativeOverlaySeekStripAxis::Ready(
                                std::sync::Arc::clone(axis),
                            )
                        }
                    },
                    range_value_secs,
                    cell_count,
                    cells,
                    thumbnail_notice,
                    wave_image,
                    wave_notice,
                    waveform_span_secs,
                    duration_secs: session.duration_secs,
                })
            }
        };
        if let Some(report) = stall_report {
            crate::logger::log(report);
        }
        if let Some(reason) = axis_unavailable {
            if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                let unavailable =
                    crate::video::seek_strip::SeekStripMaterialAvailability::Unavailable(reason);
                if player.seek_strip_material_availability() != unavailable {
                    player.set_seek_strip_material_availability(unavailable);
                    let text = reason.user_notice().to_string();
                    let resolved = crate::feedback::resolve_timing(
                        self.settings.notification_duration,
                        crate::feedback::FeedbackKind::Warning,
                        &text,
                        crate::feedback::FeedbackTiming::Seconds(2.5),
                    );
                    player.show_native_overlay_toast(
                        text,
                        true,
                        crate::feedback::FeedbackKind::Warning,
                        Some(resolved),
                    );
                }
            }
            crate::logger::log(format!(
                "[video-seek-strip] material unavailable: {reason:?}"
            ));
            self.close_video_seek_strip(crate::video::seek_strip::SeekStripCloseCause::Unavailable);
            return;
        }
        if let Some(error) = axis_failure {
            crate::logger::log(format!(
                "[video-seek-strip] axis resolution failed: {error}"
            ));
            self.close_video_seek_strip(crate::video::seek_strip::SeekStripCloseCause::Unavailable);
            return;
        }
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            if axis_became_available {
                player.set_seek_strip_material_availability(
                    crate::video::seek_strip::SeekStripMaterialAvailability::Available,
                );
            }
            player.set_native_seek_strip(overlay);
        }
        let follow_tick_needed = matches!(
            &self.video_seek_strip_runtime,
            VideoSeekStripRuntime::Open(session)
                if session.owner_fs_idx == fs_idx
                    && matches!(session.drag_state, VideoSeekStripDragState::Idle)
        ) && self.fs_cache.get(&fs_idx).is_some_and(
            |entry| matches!(entry, FsCacheEntry::Video { player, .. } if player.is_playing()),
        );
        if request_repaint {
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        } else if follow_tick_needed {
            ctx.request_repaint_after(crate::video::seek_strip::SEEK_STRIP_FOLLOW_INTERVAL);
        }
    }

    #[cfg(windows)]
    pub(crate) fn sync_native_video_tile_overlay(&mut self, ctx: &egui::Context, fs_idx: usize) {
        let current_path = match self.fs_cache.get(&fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) if player.error().is_none() => {
                Some(player.path().clone())
            }
            _ => None,
        };
        let Some(current_path) = current_path else {
            return;
        };

        if (self.video_tile_mode_active || self.video_tile_reopen_pending)
            && self.video_tile_state.is_none()
        {
            let now = std::time::Instant::now();
            let deadline = *self
                .video_tile_reopen_deadline
                .get_or_insert_with(|| now + std::time::Duration::from_secs(3));
            if now >= deadline {
                self.video_tile_reopen_pending = false;
                self.video_tile_reopen_deadline = None;
            } else {
                crate::logger::log(format!(
                    "[video-tile] reopen pending: fs_idx={fs_idx} active={} remaining_ms={:.1}",
                    self.video_tile_mode_active,
                    deadline.saturating_duration_since(now).as_secs_f64() * 1000.0
                ));
                let screen = self.video_tile_layout_size(fs_idx, ctx);
                self.video_tile_state = self.build_video_tile_state_for(fs_idx, screen);
                if self.video_tile_state.is_some() {
                    self.video_tile_mode_active = true;
                    self.video_tile_reopen_pending = false;
                    self.video_tile_reopen_deadline = None;
                } else {
                    ctx.request_repaint_after(
                        deadline
                            .saturating_duration_since(now)
                            .min(std::time::Duration::from_millis(80)),
                    );
                }
            }
        }

        let swap_pending_for_current =
            self.video_tile_swap_pending
                .as_ref()
                .is_some_and(|pending| {
                    pending.target_idx == fs_idx && pending.target_path == current_path
                });
        let mut clear_state = false;
        let tile_overlay = if let Some(state) = self.video_tile_state.as_ref() {
            if state.video_path != current_path {
                if swap_pending_for_current {
                    let open_status = self.fs_cache.get(&fs_idx).and_then(|entry| match entry {
                        FsCacheEntry::Video { player, .. } => {
                            Some(player.prep_progress().snapshot())
                        }
                        _ => None,
                    });
                    Some(Self::native_video_tile_preparing_overlay_for_path(
                        &current_path,
                        open_status,
                    ))
                } else {
                    crate::logger::log(format!(
                        "[video-tile] stale state path mismatch: fs_idx={fs_idx} old={} current={} -> keep mode and rebuild",
                        state.video_path.display(),
                        current_path.display()
                    ));
                    clear_state = true;
                    self.video_tile_reopen_pending = true;
                    self.video_tile_reopen_deadline =
                        Some(std::time::Instant::now() + std::time::Duration::from_secs(3));
                    Some(Self::native_video_tile_preparing_overlay_for_path(
                        &current_path,
                        self.fs_cache.get(&fs_idx).and_then(|entry| match entry {
                            FsCacheEntry::Video { player, .. } => {
                                Some(player.prep_progress().snapshot())
                            }
                            _ => None,
                        }),
                    ))
                }
            } else {
                let snapshot = state.worker.snapshot();
                let (progress_done, progress_total) = state.worker.progress();
                let finished = state.worker.is_finished();
                if !finished {
                    ctx.request_repaint_after(std::time::Duration::from_millis(80));
                }
                let tiles = snapshot
                    .into_iter()
                    .map(|slot| {
                        slot.map(|thumb| {
                            crate::video::native_presenter::NativeOverlayTileThumbnail {
                                target_secs: thumb.pts_secs,
                                width: thumb.width,
                                height: thumb.height,
                                rgba: thumb.rgba,
                            }
                        })
                    })
                    .collect();
                let fallback_file_name = state
                    .video_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();
                Some(crate::video::native_presenter::NativeOverlayTileOverlay {
                    interval_secs: state.interval_secs,
                    timestamps: state.timestamps.clone(),
                    tile_w: state.tile_w,
                    tile_h: state.tile_h,
                    columns: state.columns,
                    progress_done,
                    progress_total,
                    finished,
                    tiles,
                    selected_idx: state
                        .timestamps
                        .len()
                        .checked_sub(1)
                        .map(|max| state.selected_idx.min(max)),
                    fallback_file_name,
                    video_open_status: None,
                })
            }
        } else if swap_pending_for_current {
            let target_path = self
                .video_tile_swap_pending
                .as_ref()
                .map(|pending| pending.target_path.clone())
                .unwrap_or_else(|| current_path.clone());
            let open_status = self.fs_cache.get(&fs_idx).and_then(|entry| match entry {
                FsCacheEntry::Video { player, .. } if player.path() == &target_path => {
                    Some(player.prep_progress().snapshot())
                }
                _ => None,
            });
            Some(Self::native_video_tile_preparing_overlay_for_path(
                &target_path,
                open_status,
            ))
        } else if self.video_tile_reopen_pending {
            Some(Self::native_video_tile_preparing_overlay_for_path(
                &current_path,
                self.fs_cache.get(&fs_idx).and_then(|entry| match entry {
                    FsCacheEntry::Video { player, .. } => Some(player.prep_progress().snapshot()),
                    _ => None,
                }),
            ))
        } else {
            None
        };

        if clear_state {
            self.video_tile_state = None;
            self.video_tile_swap_pending = None;
        }
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            player.set_native_tile_overlay(tile_overlay);
        }
    }

    #[cfg(windows)]
    pub(super) fn native_video_tile_preparing_overlay_for_path(
        path: &std::path::Path,
        open_status: Option<crate::video::avio_progress::PreparingStatus>,
    ) -> crate::video::native_presenter::NativeOverlayTileOverlay {
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        if let Some(open_status) = open_status {
            crate::video::native_presenter::NativeOverlayTileOverlay::preparing_with_open_status(
                file_name,
                open_status,
            )
        } else {
            crate::video::native_presenter::NativeOverlayTileOverlay::preparing_with_filename(
                file_name,
            )
        }
    }

    #[cfg(windows)]
    pub(super) fn set_native_video_tile_preparing_overlay(&self, fs_idx: usize) {
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            let path = player.path().clone();
            let open_status = player.prep_progress().snapshot();
            player.set_native_tile_overlay(Some(
                Self::native_video_tile_preparing_overlay_for_path(&path, Some(open_status)),
            ));
        }
    }

    #[cfg(windows)]
    pub(super) fn handle_native_video_add_bookmark_command(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        target_secs: Option<f64>,
    ) {
        if self.fullscreen_idx != Some(fs_idx) {
            return;
        }
        self.add_native_video_bookmark(fs_idx, target_secs);
        self.mark_native_video_hud_activity(ctx);
    }

    #[cfg(windows)]
    pub(crate) fn handle_native_video_set_pin_command(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        target_secs: f64,
    ) {
        if self.fullscreen_idx != Some(fs_idx) {
            return;
        }
        self.set_native_video_pin(fs_idx, target_secs);
        self.mark_native_video_hud_activity(ctx);
    }

    #[cfg(windows)]
    pub(crate) fn handle_native_video_set_tile_pin_command(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
    ) -> bool {
        if self.fullscreen_idx != Some(fs_idx) {
            return false;
        }
        let Some((target_secs, webp)) = self.selected_native_video_tile_pin_payload(fs_idx) else {
            return false;
        };
        self.set_native_video_pin_with_webp(fs_idx, target_secs, webp);
        self.mark_native_video_hud_activity(ctx);
        true
    }

    /// P キー、リング、フルスクリーンメニューに共通する「画面上で選んでいる動画
    /// フレームをサムネイルに設定」の所有境界。タイル表示中だけは選択中タイルを使い、
    /// 通常再生中は現在の再生位置を使う。
    #[cfg(windows)]
    pub(crate) fn pin_current_native_video_frame_for_input(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
    ) -> bool {
        if self.video_tile_mode_active {
            self.handle_native_video_set_tile_pin_command(ctx, fs_idx)
        } else {
            let target_secs = self
                .fs_video_player(fs_idx)
                .map(|player| player.position())
                .unwrap_or(0.0);
            self.handle_native_video_set_pin_command(ctx, fs_idx, target_secs);
            true
        }
    }

    #[cfg(windows)]
    pub(crate) fn begin_native_video_context_menu_dismiss_click(&mut self) {
        self.native_video_context_menu_dismiss_click_started_at = Some(std::time::Instant::now());
    }

    #[cfg(windows)]
    pub(super) fn handle_native_video_delete_bookmark_command(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        id: i64,
    ) {
        if self.fullscreen_idx != Some(fs_idx) {
            return;
        }
        let Some(db) = self.user_video_bookmark_db() else {
            return;
        };
        {
            if let Err(e) = db.remove(id) {
                crate::logger::log(format!("video bookmark remove failed: {e}"));
            } else {
                self.refresh_fullscreen_video_marker_cache(fs_idx);
                self.sync_native_video_timeline_markers(fs_idx);
                // BM ループ中なら境界リストが変わったので loop_target を再計算
                self.apply_loop_mode_to_player(fs_idx);
                self.notify_bookmarks_changed();
            }
        }
        self.mark_native_video_hud_activity(ctx);
    }

    #[cfg(windows)]
    pub(super) fn handle_native_video_delete_pin_command(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
    ) {
        if self.fullscreen_idx != Some(fs_idx) {
            return;
        }
        let path = match self.fs_cache.get(&fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => Some(player.path().clone()),
            _ => None,
        };
        let Some(path) = path else { return };
        let Some(db) = self.user_video_pin_db() else {
            return;
        };
        {
            match db.remove(&path) {
                Ok(()) => {
                    self.caption_display.clear();
                    self.auto_tag_display.clear();
                    // P ピン直後の後追い WebP 補完 (`tick_pending_pin_thumb_refresh`) が
                    // 残っていると、解除後に set_pin が走ってピンが復活する (Codex P1)。
                    // 解除した path の pending はここで破棄する。
                    if self
                        .pending_pin_thumb_refresh
                        .as_ref()
                        .is_some_and(|p| p.path == path)
                    {
                        self.pending_pin_thumb_refresh = None;
                    }
                    self.video_thumb_overrides_dirty_paths.insert(path.clone());
                    if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                        player.set_native_hover_preview_pinned(false);
                    }
                    self.refresh_fullscreen_video_marker_cache(fs_idx);
                    self.sync_native_video_timeline_markers(fs_idx);
                    crate::logger::log(format!(
                        "video pin removed: {}",
                        path.file_name().and_then(|n| n.to_str()).unwrap_or("?")
                    ));
                }
                Err(e) => crate::logger::log(format!("video pin remove failed: {e}")),
            }
        }
        self.mark_native_video_hud_activity(ctx);
    }

    #[cfg(windows)]
    pub(super) fn handle_native_video_bulk_add_bookmarks_command(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        entries: Vec<(f64, String)>,
    ) {
        if self.fullscreen_idx != Some(fs_idx) {
            return;
        }
        let snapshot = match self.fs_cache.get(&fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => {
                if player.error().is_some() || player.info().is_none() {
                    None
                } else {
                    Some((player.path().clone(), player.duration()))
                }
            }
            _ => None,
        };
        let Some((path, duration)) = snapshot else {
            return;
        };
        // 動画長を超える時刻は登録しない (= 不正なリスト保護)。duration が 0 (未確定)
        // のときは range check を skip し、`finite_video_target_secs` の clamp に任せる。
        let mut prepared: Vec<(f64, Option<String>)> = Vec::with_capacity(entries.len());
        let mut skipped_out_of_range = 0usize;
        for (pts_raw, title) in entries {
            if duration > 0.0 && pts_raw > duration + 0.5 {
                skipped_out_of_range += 1;
                continue;
            }
            let pts = finite_video_target_secs(pts_raw, duration);
            let title_opt = if title.trim().is_empty() {
                None
            } else {
                Some(title)
            };
            prepared.push((pts, title_opt));
        }
        // 1 トランザクションで bulk INSERT。autocommit のオーバーヘッドを削減して
        // 大量貼り付け時に UI スレッドが長時間ブロックしないようにする (Codex P2 #2)。
        let entries_ref: Vec<(f64, Option<&str>)> = prepared
            .iter()
            .map(|(pts, t)| (*pts, t.as_deref()))
            .collect();
        let result = if entries_ref.is_empty() {
            Ok(crate::video_bookmarks::BulkAddSummary::default())
        } else {
            let Some(db) = self.user_video_bookmark_db() else {
                return;
            };
            db.bulk_add_if_no_duplicate(&path, &entries_ref, 1.0)
        };
        let (added, skipped_duplicates, errors) = match result {
            Ok(summary) => (summary.added, summary.skipped_duplicates, summary.errors),
            Err(e) => {
                crate::logger::log(format!("video bookmark bulk add failed: {e}"));
                (0, 0, prepared.len())
            }
        };
        if added > 0 {
            self.refresh_fullscreen_video_marker_cache(fs_idx);
            self.sync_native_video_timeline_markers(fs_idx);
            self.apply_loop_mode_to_player(fs_idx);
            self.notify_bookmarks_changed();
        }
        let mut msg_parts = vec![format!("一括登録: {added} 件追加")];
        if skipped_duplicates > 0 {
            msg_parts.push(format!("重複 skip {skipped_duplicates} 件"));
        }
        if skipped_out_of_range > 0 {
            msg_parts.push(format!("範囲外 {skipped_out_of_range} 件"));
        }
        if errors > 0 {
            msg_parts.push(format!("エラー {errors} 件"));
        }
        let msg = msg_parts.join(" / ");
        crate::logger::log(format!(
            "video bookmark bulk add: {msg} ({})",
            path.file_name().and_then(|n| n.to_str()).unwrap_or("?")
        ));
        self.show_native_video_feedback(
            msg,
            true,
            crate::feedback::FeedbackKind::result(errors > 0),
            crate::feedback::FeedbackTiming::Seconds(2.5),
        );
        self.mark_native_video_hud_activity(ctx);
    }

    #[cfg(windows)]
    pub(super) fn handle_native_video_export_bookmarks_command(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        seconds_only: bool,
    ) {
        if self.fullscreen_idx != Some(fs_idx) {
            return;
        }
        let path = match self.fs_cache.get(&fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => Some(player.path().clone()),
            _ => None,
        };
        let Some(path) = path else { return };
        let Some(db) = self.video_bookmark_db.as_ref() else {
            return;
        };
        let entries = db.list_marker_meta(&path);
        let count = entries.len();
        if count == 0 {
            self.show_native_video_overlay_warning(
                "コピーするブックマークがありません".to_string(),
                true,
            );
            self.mark_native_video_hud_activity(ctx);
            return;
        }
        let text = crate::video_bookmarks_parser::format_chapter_lines(&entries, seconds_only);
        ctx.copy_text(text);
        let unit_label = if seconds_only {
            "秒単位"
        } else {
            "ミリ秒精度"
        };
        let msg = format!("{count} 件をクリップボードへコピーしました ({unit_label})");
        crate::logger::log(format!(
            "video bookmark export: {msg} ({})",
            path.file_name().and_then(|n| n.to_str()).unwrap_or("?")
        ));
        self.show_native_video_overlay_toast(msg, true);
        self.mark_native_video_hud_activity(ctx);
    }

    #[cfg(windows)]
    pub(super) fn handle_native_video_clear_all_bookmarks_command(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
    ) {
        if self.fullscreen_idx != Some(fs_idx) {
            return;
        }
        let path = match self.fs_cache.get(&fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => Some(player.path().clone()),
            _ => None,
        };
        let Some(path) = path else { return };
        let Some(db) = self.user_video_bookmark_db() else {
            return;
        };
        match db.clear_for(&path) {
            Ok(()) => {
                self.refresh_fullscreen_video_marker_cache(fs_idx);
                self.sync_native_video_timeline_markers(fs_idx);
                self.apply_loop_mode_to_player(fs_idx);
                self.notify_bookmarks_changed();
                crate::logger::log(format!(
                    "video bookmark cleared for {}",
                    path.file_name().and_then(|n| n.to_str()).unwrap_or("?")
                ));
                self.show_native_video_overlay_toast(
                    "この動画のブックマークをすべて削除しました".to_string(),
                    true,
                );
            }
            Err(e) => {
                crate::logger::log(format!("video bookmark clear failed: {e}"));
                self.show_native_video_overlay_warning(
                    format!("ブックマーク削除に失敗: {e}"),
                    true,
                );
            }
        }
        self.mark_native_video_hud_activity(ctx);
    }

    #[cfg(windows)]
    pub(super) fn handle_native_video_set_bookmark_title_command(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        id: i64,
        title: String,
    ) {
        if self.fullscreen_idx != Some(fs_idx) {
            return;
        }
        let Some(db) = self.user_video_bookmark_db() else {
            return;
        };
        {
            if let Err(e) = db.update_title(id, Some(&title)) {
                crate::logger::log(format!("video bookmark title update failed: {e}"));
            } else {
                self.refresh_fullscreen_video_marker_cache(fs_idx);
                self.sync_native_video_timeline_markers(fs_idx);
                // タイトル変更だけでも boundary 起点に変化はないが、念のため apply。
                self.apply_loop_mode_to_player(fs_idx);
            }
        }
        self.mark_native_video_hud_activity(ctx);
    }

    #[cfg(windows)]
    pub(super) fn add_native_video_bookmark(&mut self, fs_idx: usize, target_secs: Option<f64>) {
        let snapshot = match self.fs_cache.get(&fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => {
                if player.error().is_some() || player.info().is_none() {
                    None
                } else {
                    let pts = target_secs.unwrap_or_else(|| player.user_seek_base_secs());
                    Some((
                        player.path().clone(),
                        finite_video_target_secs(pts, player.duration()),
                    ))
                }
            }
            _ => None,
        };
        let Some((path, pts)) = snapshot else { return };
        let Some(db) = self.user_video_bookmark_db() else {
            return;
        };
        {
            if let Err(e) = db.add(&path, pts, None, &[]) {
                crate::logger::log(format!("video bookmark add failed: {e}"));
            } else {
                crate::logger::log(format!(
                    "video bookmark added: pts={pts:.2}s {}",
                    path.file_name().and_then(|n| n.to_str()).unwrap_or("?")
                ));
                self.refresh_fullscreen_video_marker_cache(fs_idx);
                self.sync_native_video_timeline_markers(fs_idx);
                // BM ループ中なら新 bookmark を含めて loop_target を再計算
                self.apply_loop_mode_to_player(fs_idx);
                self.notify_bookmarks_changed();
            }
        }
    }

    #[cfg(windows)]
    pub(super) fn set_native_video_pin(&mut self, fs_idx: usize, target_secs: f64) {
        self.set_native_video_pin_with_webp(fs_idx, target_secs, None);
    }

    #[cfg(windows)]
    fn set_native_video_pin_with_webp(
        &mut self,
        fs_idx: usize,
        target_secs: f64,
        preencoded_webp: Option<Vec<u8>>,
    ) {
        let snapshot = match self.fs_cache.get(&fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => {
                if player.error().is_some() || player.info().is_none() {
                    None
                } else {
                    let pts = finite_video_target_secs(target_secs, player.duration());
                    let thumb = if preencoded_webp.is_some() {
                        None
                    } else {
                        player.request_seek_thumbnail(pts, 0.0);
                        player.nearest_seek_thumbnail(pts, 0.0)
                    };
                    Some((player.path().clone(), pts, thumb))
                }
            }
            _ => None,
        };
        let Some((path, pts, thumb)) = snapshot else {
            return;
        };
        if self.video_pin_db.is_none() {
            crate::logger::log("video pin: DB not open".to_string());
            return;
        }
        let webp = preencoded_webp.unwrap_or_else(|| {
            thumb
                .as_ref()
                .map(|t| {
                    let encoder = webp::Encoder::from_rgba(&t.rgba, t.width, t.height);
                    encoder.encode(75.0).to_vec()
                })
                .unwrap_or_default()
        });
        let webp_len = webp.len();
        let webp_was_empty = webp.is_empty();
        let Some(db) = self.user_video_pin_db() else {
            return;
        };
        match db.set_pin(&path, pts, &webp) {
            Ok(()) => {
                self.caption_display.clear();
                self.auto_tag_display.clear();
                self.video_thumb_overrides_dirty_paths.insert(path.clone());
                if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                    player.set_native_hover_preview_pinned(true);
                }
                self.refresh_fullscreen_video_marker_cache(fs_idx);
                self.sync_native_video_timeline_markers(fs_idx);
                crate::logger::log(format!(
                    "video pin set: pts={pts:.2}s webp={}B {}",
                    webp_len,
                    path.file_name().and_then(|n| n.to_str()).unwrap_or("?")
                ));
                // thumb worker のキャッシュに pts のフレームがまだ無いタイミングで
                // ピン留めされると webp が空になり、set_pin SQL の「空なら既存温存」
                // 保護で古いサムネが残ったまま新サムネに更新されない。後続フレームで
                // worker 完了をポーリングして DB を書き直すための pending を立てる。
                if webp_was_empty {
                    self.pending_pin_thumb_refresh = Some(PendingPinThumbRefresh {
                        fs_idx,
                        path,
                        pts,
                        started_at: std::time::Instant::now(),
                    });
                } else {
                    // 取れていれば過去の pending は不要 (同じ path 別 pts でも上書き済み)
                    self.pending_pin_thumb_refresh = None;
                }
            }
            Err(e) => crate::logger::log(format!("video pin set failed: {e}")),
        }
    }

    #[cfg(windows)]
    fn selected_native_video_tile_pin_payload(
        &self,
        fs_idx: usize,
    ) -> Option<(f64, Option<Vec<u8>>)> {
        if self.fullscreen_idx != Some(fs_idx) || !self.video_tile_mode_active {
            return None;
        }
        let state = self.video_tile_state.as_ref()?;
        let selected_idx = state
            .selected_idx
            .min(state.timestamps.len().checked_sub(1)?);
        let pts = state.timestamps.get(selected_idx).copied()?;
        let webp = state
            .worker
            .get(selected_idx)
            .as_ref()
            .map(
                |thumb| crate::video::native_presenter::NativeOverlayTileThumbnail {
                    target_secs: thumb.pts_secs,
                    width: thumb.width,
                    height: thumb.height,
                    rgba: std::sync::Arc::clone(&thumb.rgba),
                },
            )
            .as_ref()
            .and_then(encode_native_overlay_tile_thumbnail_webp);
        Some((pts, webp))
    }

    /// `tick_native_video_loop_boundary` 直後に呼ばれ、`set_native_video_pin` で
    /// 空サムネのまま set_pin された pin に対して、thumb worker が抽出を完了したら
    /// WebP に encode し直して DB に書き戻す。完了 or タイムアウトで pending を解放。
    #[cfg(windows)]
    pub(crate) fn tick_pending_pin_thumb_refresh(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_pin_thumb_refresh.as_ref() else {
            return;
        };
        // 10s タイムアウト (worker 開始から数百 ms 〜 数秒で取れるのが想定。長尺で
        // seek が遅い動画でも 10s あれば足りる)。
        if pending.started_at.elapsed() > std::time::Duration::from_secs(10) {
            crate::logger::log(format!(
                "video pin thumb refresh timed out: pts={:.2}s {}",
                pending.pts,
                pending
                    .path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("?")
            ));
            self.pending_pin_thumb_refresh = None;
            return;
        }
        // 動画切替やフルスクリーン解除で pending と現状が一致しなくなったら諦める。
        let player_path = match self.fs_cache.get(&pending.fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => Some(player.path().clone()),
            _ => None,
        };
        if self.fullscreen_idx != Some(pending.fs_idx)
            || player_path.as_ref() != Some(&pending.path)
        {
            self.pending_pin_thumb_refresh = None;
            return;
        }
        // worker キャッシュをポーリング。取れなければ再要求 (worker が次の pause で
        // request を drop していた場合の保険)。
        let thumb =
            if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&pending.fs_idx) {
                let t = player.nearest_seek_thumbnail(pending.pts, 0.0);
                if t.is_none() {
                    player.request_seek_thumbnail(pending.pts, 0.0);
                    // worker が動くまで次フレームで repaint させる
                    ctx.request_repaint_after(std::time::Duration::from_millis(80));
                }
                t
            } else {
                None
            };
        let Some(thumb) = thumb else {
            return;
        };
        let webp = {
            let encoder = webp::Encoder::from_rgba(&thumb.rgba, thumb.width, thumb.height);
            encoder.encode(75.0).to_vec()
        };
        if webp.is_empty() {
            // encode 失敗 — ループに任せて次フレーム再試行
            return;
        }
        let pts = pending.pts;
        let path = pending.path.clone();
        let fs_idx = pending.fs_idx;
        if let Some(db) = self.video_pin_db.as_ref() {
            match db.set_pin(&path, pts, &webp) {
                Ok(()) => {
                    self.caption_display.clear();
                    self.auto_tag_display.clear();
                    self.video_thumb_overrides_dirty_paths.insert(path.clone());
                    self.refresh_fullscreen_video_marker_cache(fs_idx);
                    self.sync_native_video_timeline_markers(fs_idx);
                    crate::logger::log(format!(
                        "video pin thumb refreshed: pts={pts:.2}s webp={}B {}",
                        webp.len(),
                        path.file_name().and_then(|n| n.to_str()).unwrap_or("?")
                    ));
                }
                Err(e) => crate::logger::log(format!("video pin thumb refresh failed: {e}")),
            }
        }
        self.pending_pin_thumb_refresh = None;
    }

    #[cfg(windows)]
    pub(crate) fn handle_native_video_key_event(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        key: crate::video::native_window::NativeVideoKeyEvent,
    ) -> Option<super::DetachedCloseOwner> {
        let seq = NATIVE_VIDEO_KEY_SEQUENCE
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            .wrapping_add(1);
        let presentation = self.viewer_presentation;
        let video_audio_mode = self.video_audio_mode;
        let music_vst_shell = self.music_vst_shell.is_some();
        let foreground_hwnd = foreground_observer::foreground_hwnd();
        let presenter_hwnd = self
            .pending_native_video_output_hwnds_for_fs(fs_idx)
            .map(|(hwnd, _)| hwnd)
            .or_else(|| match self.fs_cache.get(&fs_idx) {
                Some(FsCacheEntry::Video { player, .. }) => {
                    let hwnd = player.native_presenter_hwnd();
                    (hwnd != 0).then_some(hwnd)
                }
                _ => None,
            })
            .unwrap_or(0);
        let mut close_owner = None;
        let outcome =
            self.dispatch_native_video_key_event_owned(ctx, fs_idx, key, &mut close_owner);
        if crate::mouse_seek_debug::is_enabled()
            && crate::mouse_seek_debug::is_comparison_key(key.virtual_key)
        {
            let route_outcome = match (key.virtual_key, outcome) {
                (
                    0xA6,
                    NativeVideoKeyOutcome::FixedAction(NativeVideoFixedKeyAction::MouseBack),
                ) => "press_mouse_back_routed".to_string(),
                (
                    0xA7,
                    NativeVideoKeyOutcome::FixedAction(NativeVideoFixedKeyAction::MouseForward),
                ) => "press_mouse_forward_routed".to_string(),
                _ => outcome.format(),
            };
            crate::mouse_seek_debug::log_app_key(key.receipt, &route_outcome);
        }
        log_native_video_key_diagnostic(NativeVideoKeyDiagnosticRecord {
            seq,
            fs_idx,
            presentation,
            video_audio_mode,
            music_vst_shell,
            foreground_hwnd,
            presenter_hwnd,
            key,
            outcome,
        });
        close_owner
    }

    /// Native output owns completion; egui-owned music and video return navigation requests.
    pub(crate) fn is_native_video_script_surface(&self) -> bool {
        self.fullscreen_idx.is_some_and(|idx| {
            matches!(
                self.items.get(idx),
                Some(GridItem::Video(_) | GridItem::Audio(_))
            ) && !self.fs_music_view_active(idx)
                && matches!(self.fs_cache.get(&idx), Some(FsCacheEntry::Video { player, .. })
                    if player.native_source_epoch().is_some() && !player.native_presenter_hidden())
        })
    }

    /// The native overlay has its own egui context. ROOT focus is not its input ownership.
    pub(crate) fn native_video_script_input_blocked(&self) -> bool {
        self.fullscreen_idx.is_some_and(|idx| {
            matches!(self.fs_cache.get(&idx), Some(FsCacheEntry::Video { player, .. })
            if {
                let routing = player.native_overlay_input_routing_snapshot();
                routing.text_input_active || routing.modal_dialog_active
            })
        })
    }

    /// Script admission uses the same current owner facts as native key routing.
    /// Legacy key matching keeps its existing branch order and modal exceptions.
    pub(crate) fn native_video_script_action_admitted(
        &self,
        fs_idx: usize,
        action: KeyAction,
    ) -> bool {
        self.fullscreen_idx == Some(fs_idx)
            && self
                .music_vst_shell
                .as_ref()
                .is_none_or(|shell| shell.fs_idx != fs_idx)
            && !self.normalize_scan_is_modal_for_current_player(fs_idx)
            && !self.native_video_script_input_blocked()
            && self.fs_context_menu_idx.is_none()
            && !(action == KeyAction::VideoLoop && self.video_continuous_mode.is_enabled())
    }

    pub(crate) fn execute_video_key_action(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        action: KeyAction,
        surface: VideoKeyActionSurface,
    ) -> VideoKeyActionResult {
        let (result, seek_outcome) =
            self.execute_video_key_action_with_seek_outcome(ctx, fs_idx, action, surface);
        if let Some(outcome) = seek_outcome {
            self.show_video_key_seek_outcome(outcome);
        }
        if surface == VideoKeyActionSurface::EguiVideo
            && matches!(
                action,
                KeyAction::VideoVolumeUp | KeyAction::VideoVolumeDown
            )
            && matches!(&result, VideoKeyActionResult::Accepted(_))
        {
            self.persist_video_key_volume(fs_idx);
        }
        if surface == VideoKeyActionSurface::Native
            && matches!(
                action,
                KeyAction::VideoPlayPause
                    | KeyAction::VideoMute
                    | KeyAction::VideoVolumeUp
                    | KeyAction::VideoVolumeDown
                    | KeyAction::VideoLoop
                    | KeyAction::VideoSeekStart
                    | KeyAction::VideoSeekBackSmall
                    | KeyAction::VideoSeekForwardSmall
                    | KeyAction::VideoSeekBackMedium
                    | KeyAction::VideoSeekForwardMedium
                    | KeyAction::VideoSeekBackLarge
                    | KeyAction::VideoSeekForwardLarge
                    | KeyAction::VideoSeekStripToggle
                    | KeyAction::VideoPrevFile
                    | KeyAction::VideoNextFile
                    | KeyAction::VideoCapture
            )
        {
            self.request_native_video_hud_repaint(ctx);
        }
        result
    }

    pub(crate) fn persist_video_key_volume(&mut self, fs_idx: usize) {
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            self.settings.video_volume = player.volume();
            self.settings.save();
        }
    }

    pub(crate) fn show_video_key_seek_outcome(
        &mut self,
        outcome: crate::video::RelativeSeekOutcome,
    ) {
        match outcome {
            crate::video::RelativeSeekOutcome::AtStart => {
                self.show_feedback_toast("動画先頭です".to_string());
            }
            crate::video::RelativeSeekOutcome::AtEnd => {
                self.show_feedback_toast("動画末尾です".to_string());
            }
            crate::video::RelativeSeekOutcome::Seeked => {}
        }
    }

    /// The egui video key handler batches seeks and reports only its final boundary outcome.
    /// All other callers use the wrapper above; native/music retain their own existing hints.
    pub(crate) fn execute_video_key_action_with_seek_outcome(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        action: KeyAction,
        surface: VideoKeyActionSurface,
    ) -> (
        VideoKeyActionResult,
        Option<crate::video::RelativeSeekOutcome>,
    ) {
        use crate::settings::VideoSeekStep;
        use crate::ui_fullscreen::FsKeyAction;
        use VideoKeyActionSurface::{EguiMusic, EguiVideo, Native};

        let accepted = |action| (VideoKeyActionResult::Accepted(action), None);
        let rejected = || (VideoKeyActionResult::Rejected, None);
        if self.fullscreen_idx != Some(fs_idx) {
            return rejected();
        }
        // The music key path has neither frame capture nor the video seek strip.
        if surface == EguiMusic
            && matches!(
                action,
                KeyAction::VideoCapture | KeyAction::VideoSeekStripToggle
            )
        {
            return rejected();
        }
        if let Some((family, edit)) = super::operation_script_grid::script_rating_key_edit(action) {
            if surface == Native {
                let noop = self.operation_script_rating_noop(family, Some(fs_idx), edit);
                let outcome =
                    self.apply_fullscreen_shared_rating_edit_outcome(Some(fs_idx), family, edit);
                if outcome.changed
                    || outcome.target == crate::ui_fullscreen::FullscreenRatingTarget::Unavailable
                {
                    self.request_native_video_hud_repaint(ctx);
                }
                return if outcome.changed || noop {
                    accepted(FsKeyAction::default())
                } else {
                    rejected()
                };
            }
            let before = self
                .page_path_key(fs_idx)
                .or_else(|| self.rating_path_key(fs_idx));
            let changed = self.apply_fullscreen_shared_rating_edit(Some(fs_idx), family, edit);
            let mut result = FsKeyAction::default();
            match self.fullscreen_idx {
                None => result.page_transition = crate::ui_fullscreen::FsKeyPageTransition::Closed,
                Some(idx)
                    if idx != fs_idx
                        || self
                            .page_path_key(idx)
                            .or_else(|| self.rating_path_key(idx))
                            != before =>
                {
                    result.page_transition =
                        crate::ui_fullscreen::FsKeyPageTransition::Rebased { idx };
                }
                _ => {}
            }
            return if changed {
                accepted(result)
            } else {
                rejected()
            };
        }
        // Navigation and close do not require an already-decoded player.
        match action {
            KeyAction::VideoCapture => {
                let already_pending = self.capture_pending.is_some();
                self.save_video_frame_to_file(ctx, fs_idx);
                return if !already_pending && self.capture_pending.is_some() {
                    accepted(FsKeyAction::default())
                } else {
                    rejected()
                };
            }
            KeyAction::VideoCloseFullscreen => {
                return match surface {
                    Native => {
                        let result = self.handle_fullscreen_close_request_immediate();
                        accepted(FsKeyAction {
                            detached_close_owner: result.detached_close_owner,
                            ..Default::default()
                        })
                    }
                    EguiVideo => {
                        let close_owner = self.close_fullscreen_to_page_list_for_user();
                        accepted(FsKeyAction {
                            detached_close_owner: close_owner,
                            // Acceptance ends this key pass even when teardown and
                            // its return owner are deferred to the terminal effect.
                            page_transition: crate::ui_fullscreen::FsKeyPageTransition::Closed,
                            ..Default::default()
                        })
                    }
                    EguiMusic => accepted(FsKeyAction {
                        close: true,
                        ..Default::default()
                    }),
                };
            }
            KeyAction::VideoPrevFile | KeyAction::VideoNextFile => {
                let forward = action == KeyAction::VideoNextFile;
                return if surface == Native {
                    if self.try_navigate_native_video_fullscreen(
                        ctx,
                        fs_idx,
                        if forward { 1 } else { -1 },
                    ) {
                        accepted(FsKeyAction::default())
                    } else {
                        rejected()
                    }
                } else {
                    accepted(self.execute_egui_video_file_navigation(ctx, fs_idx, forward))
                };
            }
            _ => {}
        }
        if surface == EguiMusic && action == KeyAction::VideoLoop {
            self.cycle_music_loop_mode(ctx, fs_idx);
            return accepted(FsKeyAction::default());
        }
        if !matches!(self.fs_cache.get(&fs_idx), Some(FsCacheEntry::Video { .. })) {
            return rejected();
        }
        match action {
            KeyAction::VideoRotateCw | KeyAction::VideoRotateCcw => {
                if surface == EguiMusic
                    || !matches!(self.items.get(fs_idx), Some(GridItem::Video(_)))
                {
                    return rejected();
                }
                if action == KeyAction::VideoRotateCw {
                    self.rotate_image_cw(fs_idx);
                } else {
                    self.rotate_image_ccw(fs_idx);
                }
            }
            KeyAction::VideoPlayPause => {
                if surface != EguiMusic && self.video_tile_mode_active {
                    if !self.play_selected_video_tile(ctx, fs_idx) {
                        return rejected();
                    }
                } else if surface == Native {
                    self.handle_native_video_toggle_play_command(ctx, fs_idx);
                } else if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx)
                {
                    player.toggle_play();
                }
            }
            KeyAction::VideoSeekStart => {
                if surface == EguiMusic {
                    self.music_seek_start(fs_idx);
                } else {
                    if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                        player.seek(
                            0.0,
                            crate::video::SeekPlayback::StartPlayback,
                            crate::video::SeekOrigin::User,
                        );
                    }
                    if surface == Native {
                        self.maybe_start_normalize_scan_for_play_intent(fs_idx);
                    }
                }
            }
            KeyAction::VideoSeekBackSmall
            | KeyAction::VideoSeekForwardSmall
            | KeyAction::VideoSeekBackMedium
            | KeyAction::VideoSeekForwardMedium
            | KeyAction::VideoSeekBackLarge
            | KeyAction::VideoSeekForwardLarge => {
                let (step, direction) = match action {
                    KeyAction::VideoSeekBackSmall => (VideoSeekStep::Small, -1.0),
                    KeyAction::VideoSeekForwardSmall => (VideoSeekStep::Small, 1.0),
                    KeyAction::VideoSeekBackMedium => (VideoSeekStep::Medium, -1.0),
                    KeyAction::VideoSeekForwardMedium => (VideoSeekStep::Medium, 1.0),
                    KeyAction::VideoSeekBackLarge => (VideoSeekStep::Large, -1.0),
                    _ => (VideoSeekStep::Large, 1.0),
                };
                let delta = direction * self.settings.video_seek_seconds(step);
                match surface {
                    Native => self.native_video_seek_relative_with_hint(fs_idx, delta),
                    EguiMusic => self.music_seek_relative(fs_idx, delta),
                    EguiVideo => {
                        let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx)
                        else {
                            unreachable!()
                        };
                        let outcome = player.seek_relative(
                            delta,
                            crate::video::SeekPlayback::PreserveIntent,
                            crate::video::SeekOrigin::User,
                        );
                        return (
                            VideoKeyActionResult::Accepted(FsKeyAction::default()),
                            Some(outcome),
                        );
                    }
                }
            }
            KeyAction::VideoVolumeUp | KeyAction::VideoVolumeDown => {
                let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) else {
                    unreachable!()
                };
                let direction = if action == KeyAction::VideoVolumeUp {
                    1
                } else {
                    -1
                };
                let volume = crate::settings::step_video_volume_by_fader_key_step(
                    player.volume(),
                    direction,
                );
                player.set_volume(volume);
                if surface != EguiVideo {
                    self.settings.video_volume = volume;
                    self.settings.save();
                }
            }
            KeyAction::VideoMute => {
                if self.toggle_video_session_mute_for_fs_idx(fs_idx) && surface == Native {
                    self.request_native_video_hud_repaint(ctx);
                }
            }
            KeyAction::VideoLoop => {
                self.cycle_native_video_loop_common(ctx, fs_idx);
            }
            KeyAction::VideoSeekStripToggle => {
                let applied = self.apply_video_seek_strip_action(fs_idx, action);
                self.sync_native_video_seek_strip(ctx, fs_idx);
                if !applied {
                    return rejected();
                }
            }
            _ => return rejected(),
        }
        accepted(FsKeyAction::default())
    }

    /// Resolve the prefix of native dispatch through every file/folder navigation action.
    /// Later media commands cannot take precedence over those actions. Fixed-key branches in
    /// this prefix return None, so the modal scan never admits a conflicting non-navigation key.
    #[cfg(windows)]
    fn resolve_native_video_key_action(
        &self,
        fs_idx: usize,
        key: &crate::video::native_window::NativeVideoKeyEvent,
        rating_key_matches: bool,
        video_audio_vst_active: bool,
    ) -> Option<KeyAction> {
        if video_audio_vst_active {
            if key.virtual_key == 0x1B && !key.repeat && !key.shift && !key.ctrl && !key.alt {
                return None;
            }
            if !key.repeat
                && self
                    .keymap
                    .matches_vk_action(KeyAction::VideoToggleAudioMode, key)
            {
                return Some(KeyAction::VideoToggleAudioMode);
            }
        }
        if self.viewer_session_is_detached()
            && !key.repeat
            && !key.shift
            && !key.ctrl
            && !key.alt
            && matches!(key.virtual_key, 0x0D | 0x1B)
        {
            return None;
        }
        if rating_key_matches {
            return None;
        }
        let matches = |action| self.keymap.matches_vk_action(action, key);
        if !key.repeat && !self.video_audio_mode_hides_native_presenter_for(fs_idx) {
            for action in VIDEO_ADJUST_SLOT_ACTIONS {
                if matches(action) {
                    return Some(action);
                }
            }
        }
        let native_side_panel = crate::ui_helpers::fs_side_panel_key_owner(
            matches!(self.items.get(fs_idx), Some(GridItem::Video(_))),
            self.fs_music_view_active(fs_idx),
        ) == crate::ui_helpers::FsSidePanelKeyOwner::NativeVideo;
        if native_side_panel && !key.repeat && matches(KeyAction::FsToggleMetadata) {
            return Some(KeyAction::FsToggleMetadata);
        }
        for action in [
            KeyAction::VideoCloseFullscreen,
            KeyAction::VideoExternalPlayer,
            KeyAction::VideoPlayPause,
        ] {
            if !key.repeat && matches(action) {
                return Some(action);
            }
        }
        if key.virtual_key == 0x1B && !key.repeat && !key.shift && !key.ctrl && !key.alt {
            return None;
        }
        for action in [
            KeyAction::FsBackToList,
            KeyAction::VideoSeekStart,
            KeyAction::VideoRotateCw,
            KeyAction::VideoRotateCcw,
            KeyAction::ToggleAlwaysOnTop,
            KeyAction::ViewCvdSimToggle,
            KeyAction::ViewCvdSimCycle,
            KeyAction::ViewCvdSimProtan,
            KeyAction::ViewCvdSimDeutan,
            KeyAction::ViewCvdSimTritan,
            KeyAction::ViewCvdSimAchromat,
            KeyAction::ClearVideoMediaMemory,
            KeyAction::ClearBookResumePositions,
            KeyAction::ToggleDetachedViewerMode,
            KeyAction::FsDisplayMirrorToggle,
            KeyAction::FsToggleWindowMode,
            KeyAction::FsPanoramaProjection,
            KeyAction::FsPanorama,
        ] {
            if !key.repeat && matches(action) {
                return Some(action);
            }
            if action == KeyAction::ToggleAlwaysOnTop && !key.repeat {
                for script in super::operation_script_runtime::script_slot_actions(
                    crate::keymap::KeyContext::FsVideo,
                ) {
                    if matches(script) {
                        return Some(script);
                    }
                }
            }
        }
        if self.video_tile_mode_active && !key.alt && matches!(key.virtual_key, 0x25 | 0x27) {
            return None;
        }
        for action in [
            KeyAction::VideoFrameStepBack,
            KeyAction::VideoFrameStepForward,
            KeyAction::VideoSeekBackSmall,
            KeyAction::VideoSeekForwardSmall,
            KeyAction::VideoSeekBackMedium,
            KeyAction::VideoSeekForwardMedium,
            KeyAction::VideoSeekBackLarge,
            KeyAction::VideoSeekForwardLarge,
        ] {
            if matches(action) {
                return Some(action);
            }
        }
        if matches!(key.virtual_key, 0x25 | 0x27) && !key.ctrl && !key.shift && !key.alt {
            return None;
        }
        for action in [
            KeyAction::FsCtrlNavPrev,
            KeyAction::FsCtrlNavNext,
            KeyAction::FsListOrderPrev,
            KeyAction::FsListOrderNext,
            KeyAction::FsSiblingPrev,
            KeyAction::FsSiblingNext,
        ] {
            if !key.repeat && matches(action) {
                return Some(action);
            }
        }
        if matches!(key.virtual_key, 0xA6 | 0xA7) {
            return None;
        }
        for action in [KeyAction::VideoPrevFile, KeyAction::VideoNextFile] {
            if matches(action) {
                return Some(action);
            }
        }
        for action in [KeyAction::FsJumpFirst, KeyAction::FsJumpLast] {
            if !key.repeat && matches(action) {
                return Some(action);
            }
        }
        None
    }

    #[cfg(all(test, windows))]
    fn dispatch_native_video_key_event(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        key: crate::video::native_window::NativeVideoKeyEvent,
    ) -> NativeVideoKeyOutcome {
        self.dispatch_native_video_key_event_owned(ctx, fs_idx, key, &mut None)
    }

    #[cfg(windows)]
    fn dispatch_native_video_key_event_owned(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        key: crate::video::native_window::NativeVideoKeyEvent,
        close_owner: &mut Option<super::DetachedCloseOwner>,
    ) -> NativeVideoKeyOutcome {
        // 音声 VST シェル (Inc 6 ②-3): Escape はモード離脱、他キーは動画専用 (tile / frame step 等)
        // が多く audio に不適なので無視する。再生操作は HUD のマウス操作で行う。
        if self
            .music_vst_shell
            .as_ref()
            .is_some_and(|s| s.fs_idx == fs_idx)
        {
            if key.virtual_key == 0x1B && !key.repeat && !key.shift && !key.ctrl && !key.alt {
                self.exit_music_vst_shell();
                self.request_native_video_hud_repaint(ctx);
                return NativeVideoKeyOutcome::FixedAction(
                    NativeVideoFixedKeyAction::ExitMusicVstShell,
                );
            }
            return NativeVideoKeyOutcome::Blocked(NativeVideoKeyBlockReason::MusicVstShell);
        }
        // Resolve once in dispatch order. The modal gate and the branches below use this same
        // Action, so an overlapping binding cannot admit a key that dispatches elsewhere.
        let rating_key = self.keymap.native_video_rating_action(&key);
        let video_audio_vst_active = self.video_audio_vst_active_for(fs_idx);
        let resolved_action = self.resolve_native_video_key_action(
            fs_idx,
            &key,
            rating_key.is_some(),
            video_audio_vst_active,
        );
        let modal_escape_fixed =
            key.virtual_key == 0x1B && !key.repeat && !key.shift && !key.ctrl && !key.alt;
        // The VST host's audio-mode toggle exited to the music view before the scan gate.
        // Its priority is resolved above, so a conflicting navigation binding still exits VST.
        let modal_vst_exit =
            video_audio_vst_active && resolved_action == Some(KeyAction::VideoToggleAudioMode);
        if self.normalize_scan_is_modal_for_current_player(fs_idx)
            && !modal_escape_fixed
            && !modal_vst_exit
            && !matches!(
                resolved_action,
                Some(
                    KeyAction::VideoPrevFile
                        | KeyAction::VideoNextFile
                        | KeyAction::FsJumpFirst
                        | KeyAction::FsJumpLast
                        | KeyAction::FsCtrlNavPrev
                        | KeyAction::FsCtrlNavNext
                        | KeyAction::FsListOrderPrev
                        | KeyAction::FsListOrderNext
                        | KeyAction::FsSiblingPrev
                        | KeyAction::FsSiblingNext
                )
            )
        {
            return NativeVideoKeyOutcome::Blocked(NativeVideoKeyBlockReason::NormalizeModal);
        }
        // The VST host handles Escape and its audio-mode toggle before ordinary video keys.
        // Both retain their pre-modal behavior through the gate above.
        if video_audio_vst_active {
            if modal_escape_fixed {
                self.exit_video_audio_vst(ctx, fs_idx);
                self.request_native_video_hud_repaint(ctx);
                return NativeVideoKeyOutcome::FixedAction(
                    NativeVideoFixedKeyAction::ExitVideoAudioVst,
                );
            }
            if resolved_action == Some(KeyAction::VideoToggleAudioMode) {
                let outcome =
                    self.toggle_video_audio_mode(ctx, fs_idx, VideoAudioEnterSource::NativeKey);
                debug_assert_eq!(outcome, VideoAudioToggleOutcome::ExitedVst);
                self.request_native_video_hud_repaint(ctx);
                return NativeVideoKeyOutcome::FixedAction(
                    NativeVideoFixedKeyAction::ExitVideoAudioVst,
                );
            }
        }
        if self.viewer_session_is_detached()
            && !key.repeat
            && !key.shift
            && !key.ctrl
            && !key.alt
            && matches!(key.virtual_key, 0x0D | 0x1B)
        {
            *close_owner = self
                .handle_fullscreen_close_request_immediate()
                .detached_close_owner;
            return NativeVideoKeyOutcome::FixedAction(
                NativeVideoFixedKeyAction::CloseDetachedSession,
            );
        }
        let mut hud_activity = true;
        if let Some(rating_key) = rating_key {
            use crate::keymap::{RatingEdit, RatingTargetFamily};
            use crate::ui_fullscreen::FullscreenRatingTarget;
            let rating = self.apply_fullscreen_shared_rating_edit_outcome(
                Some(fs_idx),
                rating_key.family,
                rating_key.edit,
            );
            let action = match rating_key.family {
                RatingTargetFamily::Container => match rating_key.edit {
                    RatingEdit::Assign(stars) => NativeVideoFixedKeyAction::RatingContainer(stars),
                    RatingEdit::Step(direction) => {
                        NativeVideoFixedKeyAction::RatingContainerStep(direction)
                    }
                },
                RatingTargetFamily::Item => match rating_key.edit {
                    RatingEdit::Assign(stars) => NativeVideoFixedKeyAction::RatingItem(stars),
                    RatingEdit::Step(direction) => {
                        NativeVideoFixedKeyAction::RatingItemStep(direction)
                    }
                },
                RatingTargetFamily::BookPreferred => {
                    NativeVideoFixedKeyAction::RatingBookPreferred {
                        applied_to: match rating.target {
                            FullscreenRatingTarget::Book => NativeVideoBookPreferredAppliedTo::Book,
                            FullscreenRatingTarget::Item => NativeVideoBookPreferredAppliedTo::Item,
                            FullscreenRatingTarget::Unavailable => {
                                NativeVideoBookPreferredAppliedTo::Unavailable
                            }
                            FullscreenRatingTarget::Container => {
                                unreachable!("book preferred rating target")
                            }
                        },
                        edit: rating_key.edit,
                    }
                }
            };
            if rating.changed || rating.target == FullscreenRatingTarget::Unavailable {
                self.request_native_video_hud_repaint(ctx);
            }
            return NativeVideoKeyOutcome::FixedAction(action);
        }
        if !key.repeat && !self.video_audio_mode_hides_native_presenter_for(fs_idx) {
            if let Some(slot_idx) = resolved_action.and_then(|resolved| {
                VIDEO_ADJUST_SLOT_ACTIONS
                    .iter()
                    .position(|action| *action == resolved)
            }) {
                self.dispatch_video_adjust_slot_key(
                    ctx,
                    slot_idx,
                    VideoAdjustSlotInputSource::NativeKey,
                );
                return NativeVideoKeyOutcome::Action(VIDEO_ADJUST_SLOT_ACTIONS[slot_idx]);
            }
        }
        let side_panel_key_owned_by_native = crate::ui_helpers::fs_side_panel_key_owner(
            matches!(self.items.get(fs_idx), Some(GridItem::Video(_))),
            self.fs_music_view_active(fs_idx),
        )
            == crate::ui_helpers::FsSidePanelKeyOwner::NativeVideo;
        if side_panel_key_owned_by_native
            && !key.repeat
            && resolved_action == Some(KeyAction::FsToggleMetadata)
        {
            self.cycle_fs_side_panel_mode();
            let label = self.settings.fullscreen_side_panel_mode.label();
            self.show_native_video_overlay_toast(format!("パネル表示: {label}"), false);
            self.sync_native_video_metadata(fs_idx);
            self.request_native_video_hud_repaint(ctx);
            return NativeVideoKeyOutcome::Action(KeyAction::FsToggleMetadata);
        }
        let outcome = match key.virtual_key {
            _ if !key.repeat
                && matches!(
                    resolved_action,
                    Some(KeyAction::VideoRotateCw | KeyAction::VideoRotateCcw)
                ) =>
            {
                let action = resolved_action.expect("resolved video rotation");
                self.execute_video_key_action(ctx, fs_idx, action, VideoKeyActionSurface::Native);
                NativeVideoKeyOutcome::Action(action)
            }
            _ if !key.repeat && resolved_action == Some(KeyAction::VideoCloseFullscreen) => {
                if let VideoKeyActionResult::Accepted(action) = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoCloseFullscreen,
                    VideoKeyActionSurface::Native,
                ) {
                    *close_owner = action.detached_close_owner;
                }
                hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoCloseFullscreen)
            }
            // Shift+Enter: open in external player, matching the legacy egui
            // fullscreen video path.
            _ if !key.repeat && resolved_action == Some(KeyAction::VideoExternalPlayer) => {
                if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                    crate::ui_helpers::open_external_player(player.path());
                }
                NativeVideoKeyOutcome::Action(KeyAction::VideoExternalPlayer)
            }
            // Enter in tile mode: start playback from the keyboard cursor.
            _ if !key.repeat
                && self.video_tile_mode_active
                && resolved_action == Some(KeyAction::VideoPlayPause) =>
            {
                self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoPlayPause,
                    VideoKeyActionSurface::Native,
                );
                hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoPlayPause)
            }
            // Enter: play / pause.
            _ if !key.repeat && resolved_action == Some(KeyAction::VideoPlayPause) => {
                self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoPlayPause,
                    VideoKeyActionSurface::Native,
                );
                hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoPlayPause)
            }
            // Escape: close native fullscreen. If the native overlay has a text
            // editor focused this key is not forwarded here, so dialog editing
            // does not accidentally close the fullscreen window.
            // 仮 gain 適用前のモーダルスキャン中だけ ESC を cancel に優先ルーティング。
            // ProvisionalApplied 後は通常の ESC として tile/fullscreen close に使う。
            0x1B if !key.repeat && !key.shift && !key.ctrl && !key.alt => {
                if self.normalize_scan_is_modal_for_current_player(fs_idx) {
                    self.handle_cancel_normalize_scan(ctx, fs_idx);
                    NativeVideoKeyOutcome::FixedAction(
                        NativeVideoFixedKeyAction::CancelNormalizeScan,
                    )
                } else if self
                    .close_video_seek_strip(crate::video::seek_strip::SeekStripCloseCause::Escape)
                {
                    NativeVideoKeyOutcome::FixedAction(
                        NativeVideoFixedKeyAction::CloseVideoSeekStrip,
                    )
                } else if self.close_video_tile_mode() {
                    self.sync_native_video_tile_overlay(ctx, fs_idx);
                    NativeVideoKeyOutcome::FixedAction(
                        NativeVideoFixedKeyAction::CloseVideoTileMode,
                    )
                } else {
                    *close_owner = self
                        .handle_fullscreen_close_request_immediate()
                        .detached_close_owner;
                    NativeVideoKeyOutcome::FixedAction(NativeVideoFixedKeyAction::CloseFullscreen)
                }
            }
            _ if !key.repeat && resolved_action == Some(KeyAction::FsBackToList) => {
                self.close_fullscreen_to_page_list();
                hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::FsBackToList)
            }
            // W: seek to start and play.
            _ if !key.repeat && resolved_action == Some(KeyAction::VideoSeekStart) => {
                self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoSeekStart,
                    VideoKeyActionSurface::Native,
                );
                hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekStart)
            }
            _ if !key.repeat
                && matches!(
                    resolved_action,
                    Some(KeyAction::ClearVideoMediaMemory | KeyAction::ClearBookResumePositions)
                ) =>
            {
                let action = resolved_action.expect("resolved clear action");
                self.execute_saved_position_clear(action, crate::app::ActionSurface::Viewer);
                hud_activity = false;
                NativeVideoKeyOutcome::Action(action)
            }
            _ if !key.repeat
                && resolved_action
                    .is_some_and(|action| Self::CVD_SIM_ACTIONS.contains(&action)) =>
            {
                let action = resolved_action.expect("resolved CVD action");
                self.execute_cvd_sim_action(ctx, action);
                hud_activity = false;
                NativeVideoKeyOutcome::Action(action)
            }
            _ if !key.repeat && resolved_action == Some(KeyAction::ToggleAlwaysOnTop) => {
                self.toggle_always_on_top(ctx, crate::app::ActionSurface::Viewer);
                hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::ToggleAlwaysOnTop)
            }
            _ if !key.repeat
                && resolved_action
                    .and_then(super::operation_script_runtime::script_slot_number)
                    .is_some() =>
            {
                let action = resolved_action.expect("resolved script slot");
                let slot = super::operation_script_runtime::script_slot_number(action).unwrap();
                let result = self.run_script_slot(
                    ctx,
                    slot,
                    super::operation_script_runtime::ScriptInputSurface::Viewer,
                    false,
                );
                *close_owner = result.detached_close_owner().or(*close_owner);
                hud_activity = false;
                NativeVideoKeyOutcome::Action(action)
            }
            _ if !key.repeat && resolved_action == Some(KeyAction::FsDisplayMirrorToggle) => {
                self.toggle_display_mirror(ctx, DisplayMirrorSource::Key);
                hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::FsDisplayMirrorToggle)
            }
            // F12: detached viewer mode toggle. Keep this as a keymap action
            // so a future remap works when the native video HWND has focus.
            _ if !key.repeat && resolved_action == Some(KeyAction::ToggleDetachedViewerMode) => {
                // ここへ来る `repeat=false` は、**現 HWND・現 epoch が生成した
                // first-key-down** である。stale 判定を App 側でやり直さないこと:
                //
                // - 旧 presenter 由来の event は、host ごとに epoch を焼き付けた envelope を
                //   `window_event_belongs_to_generation` が落とす (src/video/mod.rs)。
                // - 押しっぱなしで新 HWND に届く auto-repeat は `WM_KEYDOWN` の
                //   previous-key-state (lParam bit 30) が立つので、上の `!key.repeat` が落とす。
                // - 切替中の新しい first-key-down も reducer へ渡し、進行中候補を中止して
                //   新しい generation の要求へ置き換える。
                //
                // 以前はここで `GetAsyncKeyState` に「今まだ押されているか」を聞いていた。
                // 処理時点の押下レベルは、既に配送された離散 event の識別子にならない ——
                // 早押しは stale 再配送と同じく false になり、**本物の連打が捨てられていた**
                // (backlog §1.124)。
                self.toggle_detached_viewer_mode();
                hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::ToggleDetachedViewerMode)
            }
            // F11: ウィンドウ / 全画面 切り替え (HUD トグルボタンと同じ動作)。
            // toggle_video_window_mode は presenter rebuild を伴うので
            // toggle_still_window_mode (設定 flip だけ) では代用できない。
            // normalize scan 中は上の `normalize_state` ガードで既に弾かれている。
            _ if !key.repeat && resolved_action == Some(KeyAction::FsToggleWindowMode) => {
                self.toggle_video_window_mode_for_input(ctx);
                hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::FsToggleWindowMode)
            }
            _ if !key.repeat && resolved_action == Some(KeyAction::FsPanoramaProjection) => {
                if self.native_video_panorama_input_active(fs_idx)
                    && self.cycle_panorama_projection().is_some()
                {
                    self.sync_native_video_panorama_state(fs_idx);
                }
                NativeVideoKeyOutcome::Action(KeyAction::FsPanoramaProjection)
            }
            _ if !key.repeat && resolved_action == Some(KeyAction::FsPanorama) => {
                self.toggle_native_video_display_mode_for_input(ctx, fs_idx);
                NativeVideoKeyOutcome::Action(KeyAction::FsPanorama)
            }
            // Tile mode: left/right move the keyboard cursor instead of seeking
            // behind the opaque tile grid. Ctrl moves by one visible row.
            0x25 | 0x27 if self.video_tile_mode_active && !key.alt => {
                self.handle_video_tile_cursor_key(ctx, fs_idx, key.ctrl, key.virtual_key == 0x25);
                let action = if key.virtual_key == 0x25 {
                    NativeVideoFixedKeyAction::TileCursorPrevious
                } else {
                    NativeVideoFixedKeyAction::TileCursorNext
                };
                NativeVideoKeyOutcome::FixedAction(action)
            }
            // Ctrl+Shift+Left / Right by default: frame step and pause.
            _ if resolved_action == Some(KeyAction::VideoFrameStepBack) => {
                self.step_video_frame(ctx, fs_idx, -1);
                NativeVideoKeyOutcome::Action(KeyAction::VideoFrameStepBack)
            }
            _ if resolved_action == Some(KeyAction::VideoFrameStepForward) => {
                self.step_video_frame(ctx, fs_idx, 1);
                NativeVideoKeyOutcome::Action(KeyAction::VideoFrameStepForward)
            }
            _ if resolved_action == Some(KeyAction::VideoSeekBackSmall) => {
                self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoSeekBackSmall,
                    VideoKeyActionSurface::Native,
                );
                hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekBackSmall)
            }
            _ if resolved_action == Some(KeyAction::VideoSeekForwardSmall) => {
                self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoSeekForwardSmall,
                    VideoKeyActionSurface::Native,
                );
                hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekForwardSmall)
            }
            _ if resolved_action == Some(KeyAction::VideoSeekBackMedium) => {
                self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoSeekBackMedium,
                    VideoKeyActionSurface::Native,
                );
                hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekBackMedium)
            }
            _ if resolved_action == Some(KeyAction::VideoSeekForwardMedium) => {
                self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoSeekForwardMedium,
                    VideoKeyActionSurface::Native,
                );
                hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekForwardMedium)
            }
            _ if resolved_action == Some(KeyAction::VideoSeekBackLarge) => {
                self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoSeekBackLarge,
                    VideoKeyActionSurface::Native,
                );
                hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekBackLarge)
            }
            _ if resolved_action == Some(KeyAction::VideoSeekForwardLarge) => {
                self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoSeekForwardLarge,
                    VideoKeyActionSurface::Native,
                );
                hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekForwardLarge)
            }
            // Left / Right: same seek granularity as the egui fullscreen path.
            0x25 if !key.ctrl && !key.shift && !key.alt => {
                let seconds = self
                    .settings
                    .video_seek_seconds(crate::settings::VideoSeekStep::Medium);
                self.native_video_seek_relative_with_hint(fs_idx, -seconds);
                NativeVideoKeyOutcome::FixedAction(NativeVideoFixedKeyAction::SeekBackMedium)
            }
            0x27 if !key.ctrl && !key.shift && !key.alt => {
                let seconds = self
                    .settings
                    .video_seek_seconds(crate::settings::VideoSeekStep::Medium);
                self.native_video_seek_relative_with_hint(fs_idx, seconds);
                NativeVideoKeyOutcome::FixedAction(NativeVideoFixedKeyAction::SeekForwardMedium)
            }
            // Plain Up / Down: navigate files, matching the egui fullscreen path.
            _ if !key.repeat && resolved_action == Some(KeyAction::FsCtrlNavPrev) => {
                crate::logger::log(format!(
                    "[input-nav] source=native-video-key action=ctrl_nav_back fs_idx={fs_idx} keymap=FsCtrlNavPrev"
                ));
                self.handle_fullscreen_ctrl_nav_context(ctx, fs_idx, false, true);
                NativeVideoKeyOutcome::Action(KeyAction::FsCtrlNavPrev)
            }
            _ if !key.repeat && resolved_action == Some(KeyAction::FsCtrlNavNext) => {
                crate::logger::log(format!(
                    "[input-nav] source=native-video-key action=ctrl_nav_forward fs_idx={fs_idx} keymap=FsCtrlNavNext"
                ));
                self.handle_fullscreen_ctrl_nav_context(ctx, fs_idx, true, true);
                NativeVideoKeyOutcome::Action(KeyAction::FsCtrlNavNext)
            }
            // Ctrl+Shift+Up / Down: use the frozen order of the last normal folder list.
            _ if !key.repeat && resolved_action == Some(KeyAction::FsListOrderPrev) => {
                self.handle_fullscreen_list_order_nav_context(ctx, fs_idx, false, true);
                NativeVideoKeyOutcome::Action(KeyAction::FsListOrderPrev)
            }
            _ if !key.repeat && resolved_action == Some(KeyAction::FsListOrderNext) => {
                self.handle_fullscreen_list_order_nav_context(ctx, fs_idx, true, true);
                NativeVideoKeyOutcome::Action(KeyAction::FsListOrderNext)
            }
            // Ctrl+PageUp / PageDown: move to the previous / next sibling folder.
            _ if !key.repeat && resolved_action == Some(KeyAction::FsSiblingPrev) => {
                self.handle_fullscreen_sibling_nav_context(ctx, fs_idx, false, true);
                NativeVideoKeyOutcome::Action(KeyAction::FsSiblingPrev)
            }
            _ if !key.repeat && resolved_action == Some(KeyAction::FsSiblingNext) => {
                self.handle_fullscreen_sibling_nav_context(ctx, fs_idx, true, true);
                NativeVideoKeyOutcome::Action(KeyAction::FsSiblingNext)
            }
            // VK_BROWSER_BACK / VK_BROWSER_FORWARD: マウス進む/戻るボタンが Browser_Back/Forward
            // keystroke として届くケース (mouse driver や AutoHotkey が変換する経路)、または
            // 上で WM_APPCOMMAND を合成 KeyDown に変換した経路。マウス戻る/進む設定を通す。
            0xA6 => {
                self.mouse_ring_nav = self
                    .apply_mouse_back_forward_button_with_repeat(
                        ctx,
                        false,
                        crate::app::ActionSurface::Viewer,
                        "native-video-key",
                        key.repeat,
                    )
                    .map(Box::new);
                NativeVideoKeyOutcome::FixedAction(NativeVideoFixedKeyAction::MouseBack)
            }
            0xA7 => {
                self.mouse_ring_nav = self
                    .apply_mouse_back_forward_button_with_repeat(
                        ctx,
                        true,
                        crate::app::ActionSurface::Viewer,
                        "native-video-key",
                        key.repeat,
                    )
                    .map(Box::new);
                NativeVideoKeyOutcome::FixedAction(NativeVideoFixedKeyAction::MouseForward)
            }
            _ if resolved_action == Some(KeyAction::VideoPrevFile) => {
                self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoPrevFile,
                    VideoKeyActionSurface::Native,
                );
                hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoPrevFile)
            }
            _ if resolved_action == Some(KeyAction::VideoNextFile) => {
                self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoNextFile,
                    VideoKeyActionSurface::Native,
                );
                hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoNextFile)
            }
            // Home / End (keymap: FsJumpFirst/FsJumpLast): jump to the first / last visible navigable item.
            // Home: 先頭アイテムへ。既に先頭なら境界トーストを出す
            // (Phase 1: 画像と挙動を揃える、Codex 第 1 ラウンド P2 反映)。
            _ if !key.repeat && resolved_action == Some(KeyAction::FsJumpFirst) => {
                let display_order = self.current_reader_order().to_vec();
                let target =
                    crate::ui_helpers::boundary_navigable_idx(&self.items, &display_order, false);
                match target {
                    Some(idx) if idx != fs_idx => {
                        self.open_native_video_fullscreen_from_input(
                            ctx,
                            idx,
                            crate::app::HistoryTrigger::UserChosen,
                        );
                    }
                    _ => {
                        self.show_native_video_boundary_toast(ctx, false);
                    }
                }
                NativeVideoKeyOutcome::Action(KeyAction::FsJumpFirst)
            }
            // End: 末尾アイテムへ。既に末尾なら境界トーストを出す。
            _ if !key.repeat && resolved_action == Some(KeyAction::FsJumpLast) => {
                let display_order = self.current_reader_order().to_vec();
                let target =
                    crate::ui_helpers::boundary_navigable_idx(&self.items, &display_order, true);
                match target {
                    Some(idx) if idx != fs_idx => {
                        self.open_native_video_fullscreen_from_input(
                            ctx,
                            idx,
                            crate::app::HistoryTrigger::UserChosen,
                        );
                    }
                    _ => {
                        self.show_native_video_boundary_toast(ctx, true);
                    }
                }
                NativeVideoKeyOutcome::Action(KeyAction::FsJumpLast)
            }
            // Shift+Up / Shift+Down: volume. Plain Up/Down remains for the
            // future full overlay phase as well, but the native HWND can already
            // perform the same item navigation without involving egui input.
            _ if self
                .keymap
                .matches_vk_action(KeyAction::VideoVolumeUp, &key) =>
            {
                self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoVolumeUp,
                    VideoKeyActionSurface::Native,
                );
                hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoVolumeUp)
            }
            _ if self
                .keymap
                .matches_vk_action(KeyAction::VideoVolumeDown, &key) =>
            {
                self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoVolumeDown,
                    VideoKeyActionSurface::Native,
                );
                hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoVolumeDown)
            }
            // M: mute
            _ if !key.repeat && self.keymap.matches_vk_action(KeyAction::VideoMute, &key) => {
                self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoMute,
                    VideoKeyActionSurface::Native,
                );
                hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoMute)
            }
            // L: loop (4 段階サイクル: Off → Full → Chapter → Bookmark)
            _ if !key.repeat && self.keymap.matches_vk_action(KeyAction::VideoLoop, &key) => {
                self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoLoop,
                    VideoKeyActionSurface::Native,
                );
                hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoLoop)
            }
            // J / K: previous / next chapter, bookmark, or pin marker.
            _ if !key.repeat
                && self
                    .keymap
                    .matches_vk_action(KeyAction::VideoMarkerPrev, &key) =>
            {
                self.jump_native_video_marker(fs_idx, false);
                NativeVideoKeyOutcome::Action(KeyAction::VideoMarkerPrev)
            }
            _ if !key.repeat
                && self
                    .keymap
                    .matches_vk_action(KeyAction::VideoMarkerNext, &key) =>
            {
                self.jump_native_video_marker(fs_idx, true);
                NativeVideoKeyOutcome::Action(KeyAction::VideoMarkerNext)
            }
            // Space in tile mode: start playback from the keyboard cursor (= Enter と同じ).
            // 動画 HUD 2 段化リデザイン (Phase 1): Space を動画プレイヤー慣習に合わせて
            // 再生/停止トグルに変更。tile mode では選択タイル再生 (= Enter と同じ tile-aware 挙動)。
            // 旧 Space = チェックトグルは削除 (チェックしたい場合は Esc → 一覧 Space)。
            _ if !key.repeat
                && self.video_tile_mode_active
                && self
                    .keymap
                    .matches_vk_action(KeyAction::VideoPlayPause, &key) =>
            {
                self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoPlayPause,
                    VideoKeyActionSurface::Native,
                );
                hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoPlayPause)
            }
            // Space: play / pause (= Enter と等価)。
            _ if !key.repeat
                && self
                    .keymap
                    .matches_vk_action(KeyAction::VideoPlayPause, &key) =>
            {
                self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoPlayPause,
                    VideoKeyActionSurface::Native,
                );
                hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoPlayPause)
            }
            // P: pin the selected tile while tile mode is open; otherwise pin the current
            // frame (= HUD 📌 button). グリッドの P と統一した
            // 「P = Pin」の mnemonic。v0.9.x で perf overlay の P から再割り当て、
            // perf overlay は F に移動した。
            _ if !key.repeat && self.keymap.matches_vk_action(KeyAction::VideoPin, &key) => {
                if !self.pin_current_native_video_frame_for_input(ctx, fs_idx) {
                    // If tile metadata is not ready or contains no timestamps, tile-mode P is
                    // an intentional no-op; falling back to playback position would pin a
                    // different frame than the highlighted tile UI suggests.
                    hud_activity = false;
                }
                NativeVideoKeyOutcome::Action(KeyAction::VideoPin)
            }
            // F: perf / framerate overlay toggle (旧 P)。Frames / FPS mnemonic。
            _ if !key.repeat
                && self
                    .keymap
                    .matches_vk_action(KeyAction::VideoPerfOverlay, &key) =>
            {
                self.video_perf_overlay_visible = !self.video_perf_overlay_visible;
                if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                    player.set_native_perf_overlay_visible(self.video_perf_overlay_visible);
                }
                NativeVideoKeyOutcome::Action(KeyAction::VideoPerfOverlay)
            }
            // Ctrl+S: save current video frame to the capture folder.
            _ if !key.repeat && self.keymap.matches_vk_action(KeyAction::VideoCapture, &key) => {
                self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoCapture,
                    VideoKeyActionSurface::Native,
                );
                hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoCapture)
            }
            // Ctrl+B: add current video frame to the active compiled book.
            _ if !key.repeat
                && self
                    .keymap
                    .matches_vk_action(KeyAction::VideoAddToActiveBook, &key) =>
            {
                self.add_current_video_frame_to_active_book(ctx, fs_idx);
                NativeVideoKeyOutcome::Action(KeyAction::VideoAddToActiveBook)
            }
            _ if self.fullscreen_idx == Some(fs_idx)
                && !key.repeat
                && self
                    .keymap
                    .matches_vk_action(KeyAction::VideoAddToCollectionTarget, &key) =>
            {
                self.add_media_shortcut_to_collection_target(fs_idx);
                NativeVideoKeyOutcome::Action(KeyAction::VideoAddToCollectionTarget)
            }
            // X / C: comparison view is static-image only. Consume as silent no-op.
            _ if !key.repeat
                && (self
                    .keymap
                    .matches_vk_action(KeyAction::VideoCompareToggle, &key)
                    || self
                        .keymap
                        .matches_vk_action(KeyAction::VideoCompareCycle, &key)
                    || self
                        .keymap
                        .matches_vk_action(KeyAction::VideoCompareWipe, &key)
                    || self
                        .keymap
                        .matches_vk_action(KeyAction::VideoCompareDiff, &key)) =>
            {
                hud_activity = false;
                NativeVideoKeyOutcome::FixedAction(NativeVideoFixedKeyAction::ComparisonUnsupported)
            }
            _ if !key.repeat
                && self
                    .keymap
                    .matches_vk_action(KeyAction::VideoAnime4kRemeasure, &key) =>
            {
                if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                    player.set_native_anime4k_state(
                        self.settings.video_anime4k_budget,
                        crate::video::native_presenter::NativeVideoAnime4kStatus::Measuring {
                            completed: 0,
                            total: crate::video::anime4k_policy::VIDEO_ANIME4K_MEASUREMENT_TOTAL,
                        },
                    );
                    player.start_native_anime4k_measurement();
                }
                NativeVideoKeyOutcome::Action(KeyAction::VideoAnime4kRemeasure)
            }
            // T: cycle the native video's scaling method. The App persists only after
            // the renderer reports a successful present with the new selection.
            _ if !key.repeat
                && self
                    .keymap
                    .matches_vk_action(KeyAction::VideoScaleFilterNext, &key) =>
            {
                let filter = self.settings.video_scale_filter.next();
                self.request_native_video_scale_settings(
                    fs_idx,
                    filter,
                    self.settings.video_downscale_smoothing_percent,
                    crate::video::VideoScaleChangeOrigin::Key,
                );
                NativeVideoKeyOutcome::Action(KeyAction::VideoScaleFilterNext)
            }
            // S: tile mode toggle.
            _ if !key.repeat
                && self
                    .keymap
                    .matches_vk_action(KeyAction::VideoTileMode, &key) =>
            {
                let screen = self.video_tile_layout_size(fs_idx, ctx);
                self.toggle_video_tile_mode(fs_idx, screen);
                self.sync_native_video_tile_overlay(ctx, fs_idx);
                NativeVideoKeyOutcome::Action(KeyAction::VideoTileMode)
            }
            _ if !key.repeat
                && self
                    .keymap
                    .matches_vk_action(KeyAction::VideoSeekStripCycle, &key) =>
            {
                self.apply_video_seek_strip_action(fs_idx, KeyAction::VideoSeekStripCycle);
                self.sync_native_video_seek_strip(ctx, fs_idx);
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekStripCycle)
            }
            _ if !key.repeat
                && self
                    .keymap
                    .matches_vk_action(KeyAction::VideoSeekStripToggle, &key) =>
            {
                self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoSeekStripToggle,
                    VideoKeyActionSurface::Native,
                );
                hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekStripToggle)
            }
            _ if !key.repeat
                && self
                    .keymap
                    .matches_vk_action(KeyAction::VideoSeekStripNone, &key) =>
            {
                self.apply_video_seek_strip_action(fs_idx, KeyAction::VideoSeekStripNone);
                self.sync_native_video_seek_strip(ctx, fs_idx);
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekStripNone)
            }
            _ if !key.repeat
                && self
                    .keymap
                    .matches_vk_action(KeyAction::VideoSeekStripThumbnails, &key) =>
            {
                self.apply_video_seek_strip_action(fs_idx, KeyAction::VideoSeekStripThumbnails);
                self.sync_native_video_seek_strip(ctx, fs_idx);
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekStripThumbnails)
            }
            _ if !key.repeat
                && self
                    .keymap
                    .matches_vk_action(KeyAction::VideoSeekStripWaveform, &key) =>
            {
                self.apply_video_seek_strip_action(fs_idx, KeyAction::VideoSeekStripWaveform);
                self.sync_native_video_seek_strip(ctx, fs_idx);
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekStripWaveform)
            }
            // B: add video bookmark.
            _ if !key.repeat
                && self
                    .keymap
                    .matches_vk_action(KeyAction::VideoBookmark, &key) =>
            {
                self.add_native_video_bookmark(fs_idx, None);
                NativeVideoKeyOutcome::Action(KeyAction::VideoBookmark)
            }
            // Z (default): 動画→音声モードへ切り替え (映像を消して音楽ビューで聴く、Inc 7)。
            // enter_video_audio_mode 内で音声トラック無し / detached / switch 中などは弾かれる。
            _ if !key.repeat
                && self
                    .keymap
                    .matches_vk_action(KeyAction::VideoToggleAudioMode, &key) =>
            {
                self.toggle_video_audio_mode(ctx, fs_idx, VideoAudioEnterSource::NativeKey);
                NativeVideoKeyOutcome::Action(KeyAction::VideoToggleAudioMode)
            }
            _ if !key.repeat
                && self
                    .keymap
                    .matches_vk_action(KeyAction::VideoNextAudioTrack, &key) =>
            {
                if let Some(label) = self.cycle_video_audio_track(fs_idx) {
                    self.show_native_video_overlay_toast(label, false);
                    self.sync_native_video_metadata(fs_idx);
                }
                NativeVideoKeyOutcome::Action(KeyAction::VideoNextAudioTrack)
            }
            _ => {
                hud_activity = false;
                NativeVideoKeyOutcome::NoMatch
            }
        };
        if hud_activity {
            self.request_native_video_hud_repaint(ctx);
        }
        outcome
    }

    #[cfg(windows)]
    pub(crate) fn request_native_video_scale_settings(
        &self,
        fs_idx: usize,
        filter: crate::settings::VideoScaleFilter,
        smoothing_percent: u32,
        origin: crate::video::VideoScaleChangeOrigin,
    ) -> bool {
        let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) else {
            return false;
        };
        let anime4k_variant = if filter == crate::settings::VideoScaleFilter::Anime {
            let (variant, status, should_measure) = self.native_video_anime4k_selection(player);
            player.set_native_anime4k_state(self.settings.video_anime4k_budget, status);
            if should_measure {
                player.start_native_anime4k_measurement();
            }
            variant
        } else {
            None
        };
        player.request_native_video_scale_settings(
            filter,
            smoothing_percent,
            anime4k_variant,
            origin,
        );
        true
    }

    #[cfg(windows)]
    fn native_video_anime4k_selection(
        &self,
        player: &crate::video::VideoPlayer,
    ) -> (
        Option<crate::video::anime4k_policy::VideoAnime4kVariant>,
        crate::video::native_presenter::NativeVideoAnime4kStatus,
        bool,
    ) {
        use crate::video::anime4k_policy::{VideoAnime4kSelection, select_video_anime4k_variant};
        let Some(adapter) = self.native_video_anime4k_adapter.as_ref() else {
            return (
                None,
                crate::video::native_presenter::NativeVideoAnime4kStatus::Waiting,
                false,
            );
        };
        let Some((width, height, fps)) = player.native_video_info_for_anime4k() else {
            return (
                None,
                crate::video::native_presenter::NativeVideoAnime4kStatus::Waiting,
                false,
            );
        };
        let cache = self
            .settings
            .video_anime4k_measurement
            .as_ref()
            .filter(|cache| cache.is_valid_for(adapter));
        let fixed = self.settings.video_anime4k_budget.fixed_variant().is_some();
        if cache.is_none() && !fixed {
            return (
                None,
                crate::video::native_presenter::NativeVideoAnime4kStatus::Measuring {
                    completed: 0,
                    total: crate::video::anime4k_policy::VIDEO_ANIME4K_MEASUREMENT_TOTAL,
                },
                true,
            );
        }
        let measurements = cache.map(|cache| cache.points.as_slice()).unwrap_or(&[]);
        let selection = select_video_anime4k_variant(
            measurements,
            self.settings.video_anime4k_budget,
            u64::from(width).saturating_mul(u64::from(height)),
            if fps.is_finite() && fps > 0.0 {
                fps
            } else {
                30.0
            },
            adapter.anime4k_vram_budget_bytes(),
        );
        match selection {
            VideoAnime4kSelection::Selected {
                variant,
                predicted_us,
                budget_us,
                required_vram_bytes,
            } => {
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "native_presenter",
                        "video_anime4k_variant_selected",
                        None,
                        0,
                        &[
                            ("variant", serde_json::Value::from(variant.label())),
                            ("predicted_us", serde_json::Value::from(predicted_us)),
                            (
                                "budget_us",
                                budget_us
                                    .map(serde_json::Value::from)
                                    .unwrap_or(serde_json::Value::Null),
                            ),
                            (
                                "source_pixels",
                                serde_json::Value::from(
                                    u64::from(width).saturating_mul(u64::from(height)),
                                ),
                            ),
                            ("fps", serde_json::Value::from(fps)),
                            (
                                "required_vram_bytes",
                                serde_json::Value::from(required_vram_bytes),
                            ),
                        ],
                    );
                }
                (
                    Some(variant),
                    crate::video::native_presenter::NativeVideoAnime4kStatus::Active {
                        variant,
                        predicted_us,
                        budget_us,
                    },
                    false,
                )
            }
            VideoAnime4kSelection::Fallback(reason) => {
                self.log_native_video_anime4k_fallback(reason);
                (
                    None,
                    crate::video::native_presenter::NativeVideoAnime4kStatus::Fallback(reason),
                    false,
                )
            }
        }
    }

    #[cfg(windows)]
    fn log_native_video_anime4k_fallback(
        &self,
        reason: crate::video::anime4k_policy::VideoAnime4kFallbackReason,
    ) {
        static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let count = COUNT
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            .saturating_add(1);
        crate::logger::log(format!(
            "[native-video] Anime4K fallback reason={} count={count}",
            reason.perf_name()
        ));
        if crate::perf::is_enabled() {
            crate::perf::event(
                "native_presenter",
                "video_anime4k_fallback",
                None,
                0,
                &[
                    ("reason", serde_json::Value::from(reason.perf_name())),
                    ("count", serde_json::Value::from(count)),
                ],
            );
        }
    }

    #[cfg(windows)]
    pub(super) fn jump_native_video_marker(&mut self, fs_idx: usize, next: bool) {
        const NAV_MARKER_EPSILON: f64 = 0.5;
        // 「すでに先頭」と判定する閾値。マーカースキップ用 NAV_MARKER_EPSILON (0.5s) とは別に
        // ここを小さく取ることで、現在位置 0.1s〜0.5s で J を押しても先頭へジャンプできる。
        const ALREADY_AT_START_TOL: f64 = 0.05;
        let markers = self.collect_video_nav_markers(fs_idx);
        let current = self
            .fs_video_player(fs_idx)
            .map(|p| p.user_seek_base_secs())
            .unwrap_or(0.0);
        let target = if next {
            markers
                .iter()
                .find(|marker| marker.pts > current + NAV_MARKER_EPSILON)
                .cloned()
        } else {
            markers
                .iter()
                .rev()
                .find(|marker| marker.pts < current - NAV_MARKER_EPSILON)
                .cloned()
        };
        match target {
            Some(marker) => {
                if let Some(player) = self.fs_video_player(fs_idx) {
                    player.seek(
                        marker.pts,
                        crate::video::SeekPlayback::PreserveIntent,
                        crate::video::SeekOrigin::User,
                    );
                }
                // CH/BM ループ中ならマーカージャンプ後に loop_target を更新
                self.apply_loop_mode_to_player(fs_idx);
                self.maybe_start_normalize_scan_for_play_intent(fs_idx);
                let direction = if next { "次の" } else { "前の" };
                let kind_label = match marker.kind {
                    crate::ui_fullscreen::NavMarkerKind::Chapter => "チャプター",
                    crate::ui_fullscreen::NavMarkerKind::Bookmark => "ブックマーク",
                    crate::ui_fullscreen::NavMarkerKind::Pin => "ピン",
                };
                let toast = match (marker.kind, marker.title.as_deref()) {
                    (crate::ui_fullscreen::NavMarkerKind::Chapter, Some(title))
                    | (crate::ui_fullscreen::NavMarkerKind::Bookmark, Some(title))
                        if !title.is_empty() =>
                    {
                        format!(
                            "{} {}{}: {}",
                            crate::ui_helpers::format_hms(marker.pts),
                            direction,
                            kind_label,
                            title
                        )
                    }
                    _ => format!(
                        "{} {}{}",
                        crate::ui_helpers::format_hms(marker.pts),
                        direction,
                        kind_label
                    ),
                };
                self.show_feedback_toast(toast);
            }
            None if !next && current > ALREADY_AT_START_TOL => {
                // J キーで前のマーカーが見つからない (= 最初のマーカー手前または空) かつ
                // 既に先頭に居なければ動画先頭へ seek。
                if let Some(player) = self.fs_video_player(fs_idx) {
                    player.seek(
                        0.0,
                        crate::video::SeekPlayback::PreserveIntent,
                        crate::video::SeekOrigin::User,
                    );
                }
                self.apply_loop_mode_to_player(fs_idx);
                self.maybe_start_normalize_scan_for_play_intent(fs_idx);
                // native presenter 経路では overlay 上にトーストを出す (= HUD と整合)
                self.show_native_video_overlay_toast(
                    format!("{} 動画先頭", crate::ui_helpers::format_hms(0.0)),
                    false,
                );
            }
            None => {
                // K キーでマーカーが無い (= 末尾以降) ケース、
                // または J キーで既に先頭にいるケースは何もしない。
            }
        }
    }

    #[cfg(windows)]
    pub(super) fn toggle_native_video_vst3_gui(&mut self) {
        let opening = !self.show_vst3_manager;
        self.show_vst3_manager = opening;
        if let Some(hwnd) = self.native_video_presenter_hwnd() {
            self.dsp_bridge.set_existing_guis_owner_to_hwnd(hwnd);
            self.native_video_owner_synced_hwnd = hwnd;
        }
        // 実機修正 (2026-05-13 仕様修正): user_hidden は **clear しない**。
        //
        // ## 背景
        // 2026-05-12 に「VST ボタン無反応」の修正として settings + runtime 双方の
        // `user_hidden` を clear する実装を入れたが、ユーザー報告:
        // 「設定に関係なくすべての VST プラグインが表示される。前回表示していたもののみが
        //  表示される仕様」 — つまり個別 × で閉じた slot は VST ボタン全表示でも skip される
        // のが正しい仕様。
        //
        // ## 当時の bug の真因 (推定)
        // 原 bug 「VST ボタン押しても何も出ない」は user_hidden ではなく、cross-process
        // `SetWindowPos(clamp)` で bridge が GUI スレッドタイムアウト → 自殺 →
        // editor HWND が全部 stale、という別の問題が原因だった可能性が高い。
        // clamp 削除後は bridge が安定するので、この user_hidden clear は不要になった。
        //
        // ## 個別表示再開の経路
        // 個別に hide した slot を再表示したい場合は、VST3 設定パネルのチェーンスロット
        // 行から GUI ボタンを押すことで個別に再表示できる (`show_native_video_vst3_slot_gui`
        // が `user_hidden=false` を clear する)。
        self.dsp_bridge.set_all_guis_topmost(opening);
        std::sync::Arc::clone(&self.dsp_bridge).set_all_guis_visible_async(opening);
        // T23 (Claude R3-11): bridge が `Disabled` / `Error` のときは settings 永続化を
        // スキップする。bridge 死亡時に opening=true で save すると次回起動時に「VST3 GUI
        // 表示」設定が残り、bridge 再起動時に予期せず全 GUI が一斉に開く違和感がある。
        // 「ユーザーが今操作した結果が表に出ていない」ときは settings を変えない方針。
        if matches!(
            self.dsp_bridge.state(),
            crate::video::dsp::DspState::Enabled
        ) {
            self.settings.vst3_gui_visible = opening;
            self.settings.save();
        } else {
            crate::logger::log(format!(
                "toggle_native_video_vst3_gui: bridge state={:?}, skipping settings save",
                self.dsp_bridge.state()
            ));
        }
    }

    /// 音声 VST シェルに入る (music Inc 6 ②-3、B-prime)。走行中の headless audio player に
    /// native presenter を live-attach する。owner/HUD 登録とプラグイン GUI 表示は presenter
    /// HWND が publish されて fullscreen owner 登録が済んでから `tick_music_vst_shell` が行う
    /// (HWND 未確定で GUI を出すと editor が main HWND に生成され z-order が壊れる、Codex High)。
    /// 音声スレッド・音楽解析状態には触れないので無中断。呼び出し元は音楽 HUD の VST ボタン
    /// (`draw_music_bottom_hud`、Inc 6 ②-4)。
    #[cfg(windows)]
    pub(crate) fn enter_music_vst_shell(&mut self, ctx: &egui::Context, fs_idx: usize) {
        if self.music_vst_shell.is_some() {
            return;
        }
        // 音声アイテムのみ。
        if !matches!(self.items.get(fs_idx), Some(GridItem::Audio(_))) {
            return;
        }
        // VST owner/HUD 機構は OFF モードのメイン fullscreen 前提。detached / 複数
        // ウィンドウ mode ではチェーン処理だけを共有し、GUI は開かない。
        if !self.vst3_playback_ui_context_is_main_fullscreen() {
            self.show_feedback_warning(
                "VST はメインウィンドウのフルスクリーンでのみ使用できます".to_string(),
            );
            return;
        }
        if !self.settings.vst3_enabled
            || !matches!(
                self.dsp_bridge.state(),
                crate::video::dsp::DspState::Enabled
            )
        {
            self.show_feedback_warning("VST3 が有効ではありません".to_string());
            return;
        }
        let Some((placement, rect, owner_hwnd)) =
            self.native_video_target_for_presentation(ViewerPresentation::Fullscreen)
        else {
            return;
        };
        let file_name = match self.items.get(fs_idx) {
            Some(GridItem::Audio(path)) => path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("audio")
                .to_string(),
            _ => "audio".to_string(),
        };
        let Some(config) = super::native_video_presenter_config(
            owner_hwnd,
            rect,
            placement,
            true, // activate_on_show (fullscreen)
            self.window_visible,
            file_name,
            self.video_perf_overlay_visible,
            false, // initial_tile_overlay: 音声は preparing タイルを出さない
            true,  // vst3_available
            self.checked.contains(&fs_idx), // checked: グリッドのチェック状態 (動画 HUD と同じ)
            self.settings.ui_scale_factor,
            self.settings.text_contrast,
            self.settings.ui_font.clone(),
            self.settings.fullscreen_cursor_hide_delay_secs,
            Some(self.dsp_bridge.editor_ui_snapshot()),
            self.main_hwnd.unwrap_or(0) as u64,
            self.creative_lut_library.video_snapshot(
                &self.settings.creative_luts,
                &self.settings.video_adjustments,
                &self.settings.video_preset_slots,
            ),
            self.settings.video_scale_filter,
            self.settings.video_downscale_smoothing_percent,
            self.settings.video_anime4k_budget,
            self.settings.fullscreen_video_margin_color,
            self.native_chrome_snapshot(fs_idx),
            true, // audio_only (frameless present、Inc 6 ②-1)
        ) else {
            return;
        };
        let mut config = config;
        config.user_rotation = self.video_user_rotation_for_idx(fs_idx);
        let config = self.initialize_native_display_color_config(config);
        let attach = match self.fs_cache.get_mut(&fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => {
                player.attach_native_output_from_config(config)
            }
            _ => Err("音声プレイヤーが見つかりません".to_string()),
        };
        match attach {
            Ok(()) => {
                self.video_zoom_state = None;
                self.music_vst_shell = Some(super::MusicVstShell {
                    fs_idx,
                    activated: false,
                });
                // audio-only VST shell も同じ native overlay を使うため、動画と同じ
                // 上下バー表示モードを含む metadata/settings snapshot を直ちに同期する。
                self.sync_native_video_metadata(fs_idx);
                // presenter HWND publish → owner 登録 → tick で GUI 表示、と数フレームかかる。
                // 一時停止中の音声はアイドルで repaint が止まるので、activation に到達するよう
                // ここで明示的に起こす (tick も pending 中は継続 repaint する、Codex Medium)。
                ctx.request_repaint();
                crate::logger::log(format!("[music-vst] entered VST shell for fs_idx={fs_idx}"));
            }
            Err(err) => {
                self.show_feedback_warning(format!("VST 画面を開けません: {err}"));
                crate::logger::log(format!("[music-vst] attach failed: {err}"));
            }
        }
    }

    /// 音声 VST シェルの per-frame 駆動 (Inc 6 ②-3)。**`ensure_native_video_front` の後**に呼ぶ。
    /// presenter HWND が publish されて fullscreen owner 登録が済んだら
    /// (= `native_video_front_synced_hwnd == hwnd`)、プラグイン GUI を表示 + topmost にして
    /// `show_vst3_manager` を立てる。owner 登録前に GUI を出すと editor が main HWND に生成
    /// されるので必ず synced を待つ (Codex High)。`show_vst3_manager` もここで初めて立てる
    /// ことで、egui VST マネージャ窓が native 被覆前に音楽ビューへ 1 フレちらつくのを防ぐ。
    #[cfg(windows)]
    pub(crate) fn tick_music_vst_shell(&mut self, ctx: &egui::Context) {
        if !self
            .video_presentation_transition
            .z_order_recovery_permitted()
        {
            return;
        }
        let Some(shell) = self.music_vst_shell else {
            return;
        };
        if shell.activated {
            return;
        }
        if !matches!(self.viewer_presentation, ViewerPresentation::Fullscreen) {
            return;
        }
        let hwnd = match self.fs_cache.get(&shell.fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => player.native_presenter_hwnd(),
            _ => 0,
        };
        // owner 登録済み (ensure_native_video_front が synced=hwnd をセット + register_fullscreen_owner)
        // を待つ。まだなら pending 継続なので、一時停止中でも次フレームを起こして polling を
        // 続ける (Codex Medium: 一時停止音声だと自然な repaint が来ない)。
        if hwnd == 0 || self.native_video_front_synced_hwnd != hwnd {
            ctx.request_repaint();
            return;
        }
        self.dsp_bridge.set_existing_guis_owner_to_hwnd(hwnd);
        self.native_video_owner_synced_hwnd = hwnd;
        self.show_vst3_manager = true;
        self.dsp_bridge.set_all_guis_topmost(true);
        std::sync::Arc::clone(&self.dsp_bridge).set_all_guis_visible_async(true);
        if matches!(
            self.dsp_bridge.state(),
            crate::video::dsp::DspState::Enabled
        ) && !self.settings.vst3_gui_visible
        {
            self.settings.vst3_gui_visible = true;
            self.settings.save();
        }
        if let Some(s) = self.music_vst_shell.as_mut() {
            s.activated = true;
        }
        crate::logger::log(format!(
            "[music-vst] activated VST GUIs for fs_idx={} hwnd=0x{:x}",
            shell.fs_idx, hwnd
        ));
    }

    /// 音声 VST シェルを抜けて egui 音楽ビューへ戻る (Inc 6 ②-3)。presenter HWND が生きて
    /// いるうちに VST GUI を main へ re-owner + hide (dying HWND に owner された孤児 window を
    /// 防ぐ) → owner/HUD 登録を明示クリア → native 出力だけ drop (presenter スレッド
    /// cancel+join)。音声スレッド・音楽解析状態 (解析/spectrum/bookmark/normalize) には
    /// 触れない (無中断・状態保持)。冪等 (シェル未在なら no-op)。
    #[cfg(windows)]
    pub(crate) fn exit_music_vst_shell(&mut self) {
        let Some(shell) = self.music_vst_shell.take() else {
            return;
        };
        // close_fullscreen の VST cleanup と同じ順序で GUI を main へ戻して隠す。
        self.dsp_bridge.set_existing_guis_owner_to_main();
        self.dsp_bridge.set_all_guis_visible(false);
        self.dsp_bridge.set_all_guis_topmost(false);
        self.show_vst3_manager = false;
        self.native_video_owner_synced_hwnd = 0;
        if self.settings.vst3_gui_visible {
            self.settings.vst3_gui_visible = false;
            self.settings.save();
        }
        // owner/HUD 登録を明示クリア。native 出力の drop は非同期 join なので、次フレームの
        // ensure_native_video_front (hwnd==0 経路) を待たずここで外す (§5.9)。
        self.dsp_bridge.set_hud_hwnd(0);
        self.dsp_bridge.unregister_fullscreen_owner();
        self.vst_geometry_tracker.clear();
        self.native_video_front_synced_hwnd = 0;
        self.native_video_front_last_raise = None;
        self.native_video_front_recover_after_external_foreground = false;
        // native 出力だけ drop (presenter スレッド cancel+join)。音声は不触。
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get_mut(&shell.fs_idx) {
            let _ = player.take_native_output();
        }
        // clear_music_view_state は呼ばない (解析/spectrum/bookmark/normalize を保持)。
        crate::logger::log(format!(
            "[music-vst] exited VST shell for fs_idx={}",
            shell.fs_idx
        ));
    }

    /// 音声 VST シェル中に native presenter イベントを通してよいか (Inc 6 ②-3)。再生・音量・
    /// VST パネル/スロット・normalize・perf・Window (キーは key handler 側で個別 gate) は通す。
    /// 動画フレーム専用 (tile / frame step / サムネ / フレームコピー / 保存 / compact) と、
    /// 動画ブックマーク・タグ/★・ナビ・placement は audio に不適なので no-op。close と
    /// ToggleVst3Gui は呼び出し側で「シェル離脱」に振るのでここには渡らない。
    #[cfg(windows)]
    fn native_event_allowed_in_music_shell(event: &crate::video::NativeVideoOutputEvent) -> bool {
        use crate::video::NativeVideoOutputEvent as Ev;
        matches!(
            event,
            Ev::Window(_)
                | Ev::Seek { .. }
                | Ev::SeekToStartAndPlay
                | Ev::TogglePlay
                | Ev::ToggleMute
                // ToggleLoop / ToggleContinuous は動画用 helper (chapter/freshness gate の意味が
                // audio とずれる) に流れるので no-op。ループ/連続は egui 音楽ビューで設定する
                // (Codex Medium)。
                | Ev::SetVolume { .. }
                | Ev::SetPlaybackSpeed { .. }
                | Ev::SelectAudioTrack { .. }
                | Ev::TogglePerfOverlay
                | Ev::ToggleSidePanelMode
                | Ev::ToggleBarLock { .. }
                | Ev::ToggleClickInfoOpen
                | Ev::CloseInfoPanel
                | Ev::ToggleInfoPanelLock
                | Ev::SetVst3PanelVisible { .. }
                | Ev::SetVst3PanelPos { .. }
                | Ev::Vst3ShowSlotGui { .. }
                | Ev::Vst3HideSlotGui { .. }
                | Ev::Vst3SetBypass { .. }
                | Ev::Vst3LoadChainSlot { .. }
                | Ev::Vst3SaveChainSlot { .. }
                | Ev::ToggleNormalize
                | Ev::DisableNormalize
                | Ev::CancelNormalizeScan
        )
    }

    /// 「動画→音声モード」に入る (Inc 7 hidden presenter、docs §5.7.0)。走行中の動画プレイヤーの
    /// native presenter を **drop せず retire** する。Fullscreen では egui 音楽 viewport の
    /// Focus acknowledgement 後に hide し、MainWindow / DetachedWindow では直ちに hide する。
    /// presenter は consume-and-hold でデコードを続けたまま音楽ビューを表示する。音声スレッド (pump / CPAL /
    /// decoder の audio 経路 / `DspBridge` / normalize / 解析状態) には一切触れないので **音声は
    /// 無中断**。presenter を生かすので exit も show するだけで済み、seek せず音切れが起きない。
    /// owner/HUD/VST GUI の後始末は presenter HWND が生きているうちに `exit_music_vst_shell` と同じ
    /// 順序で行い、孤児 VST window を防ぐ (Codex 7c 設計)。
    ///
    /// 呼び出し元 = native Z キー、動画 HUD の「音声モード」ボタン
    /// (`NativeVideoOutputEvent::ToggleAudioMode`)、音声モード維持 source-swap の deferred completion。
    #[cfg(windows)]
    pub(crate) fn reset_video_audio_side_panel_sessions(&mut self, fs_idx: usize) {
        self.music_transcript_panel.reset();
        self.music_left_panel_active = false;
        self.music_right_panel_active = false;
        self.music_left_panel_open = crate::ui_helpers::MetadataPanelOpenState::Closed;
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            player.reset_native_side_panel_session();
        }
    }

    /// `VideoToggleAudioMode` の単一 semantic owner。
    ///
    /// VST 表示中は `fs_music_view_active` が false になるため、music-view 判定を enter/exit の
    /// 排他に使わない。VST → 音声モード → 通常動画の順に既存状態を直接見て遷移を選ぶ。
    pub(crate) fn toggle_video_audio_mode(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        source: VideoAudioEnterSource,
    ) -> VideoAudioToggleOutcome {
        if self.video_audio_vst_active_for(fs_idx) {
            self.exit_video_audio_vst(ctx, fs_idx);
            VideoAudioToggleOutcome::ExitedVst
        } else if self.video_audio_mode == Some(fs_idx) {
            self.exit_video_audio_mode(ctx, fs_idx);
            VideoAudioToggleOutcome::RequestedVideoModeExit
        } else {
            VideoAudioToggleOutcome::RequestedAudioModeEnter(
                self.enter_video_audio_mode(ctx, fs_idx, source),
            )
        }
    }

    #[cfg(windows)]
    fn arm_video_audio_presenter_retirement(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        entry_target: Option<super::VideoAudioPhysicalTarget>,
    ) -> bool {
        let Some(owner) = self.video_audio_presenter_owner_for(fs_idx) else {
            self.video_audio_mode_runtime = None;
            return false;
        };
        let presenter_hidden = self.fs_cache.get(&fs_idx).is_some_and(|entry| match entry {
            FsCacheEntry::Video { player, .. } => player.native_presenter_hidden(),
            _ => false,
        });
        let phase = if presenter_hidden {
            super::VideoAudioPresenterPhase::SettledHidden
        } else if self.viewer_presentation == ViewerPresentation::Fullscreen {
            super::VideoAudioPresenterPhase::ViewportHandoff {
                stage: super::VideoAudioViewportHandoffStage::AwaitingPresentation,
                viewport_generation: self.fs_viewport_generation,
            }
        } else {
            super::VideoAudioPresenterPhase::HideRequested {
                after_hidden: super::VideoAudioAfterHidden::ContinueAudio,
            }
        };
        self.video_audio_mode_runtime = Some(super::VideoAudioModeRuntime {
            fs_idx,
            entry_target,
            presenter_owner: owner,
            presenter_phase: phase,
        });

        if presenter_hidden {
            return true;
        }
        if self.viewer_presentation == ViewerPresentation::Fullscreen {
            // A native-video backdrop or the egui music viewport left by a VST host must be
            // retired so the next render takes the one-shot hidden builder -> paint ->
            // Visible+Focus path. The presenter remains visible until that viewport reports
            // exact Some(true) focus.
            self.hide_native_video_black_backdrop_if_shown(ctx);
        } else if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            player.set_native_window_visible(false);
        }
        true
    }

    #[cfg(windows)]
    fn rearm_video_audio_presenter_retirement(&mut self, ctx: &egui::Context, fs_idx: usize) {
        let entry_target = self
            .video_audio_mode_runtime
            .as_ref()
            .and_then(|runtime| runtime.entry_target)
            .or_else(|| {
                self.native_video_target_for_presentation(self.viewer_presentation)
                    .map(super::VideoAudioPhysicalTarget::from_tuple)
            });
        if !self.arm_video_audio_presenter_retirement(ctx, fs_idx, entry_target) {
            crate::logger::log(format!(
                "[video-audio] presenter retirement could not be re-armed fs_idx={fs_idx}"
            ));
        }
    }

    #[cfg(windows)]
    pub(crate) fn mark_video_audio_music_viewport_focus_requested(
        &mut self,
        viewport_id: egui::ViewportId,
    ) {
        let Some(runtime) = self.video_audio_mode_runtime else {
            return;
        };
        let super::VideoAudioPresenterPhase::ViewportHandoff {
            stage: super::VideoAudioViewportHandoffStage::AwaitingPresentation,
            viewport_generation,
        } = runtime.presenter_phase
        else {
            return;
        };
        if viewport_id != self.fullscreen_viewport_id()
            || viewport_generation != self.fs_viewport_generation
            || self.viewer_presentation != ViewerPresentation::Fullscreen
            || self.video_audio_vst.is_some()
            || !self.video_audio_presenter_owner_matches(runtime.presenter_owner)
        {
            self.cancel_video_audio_viewport_handoff("focus_request_identity_mismatch");
            return;
        }
        if let Some(runtime) = self.video_audio_mode_runtime.as_mut() {
            runtime.presenter_phase = super::VideoAudioPresenterPhase::ViewportHandoff {
                stage: super::VideoAudioViewportHandoffStage::AwaitingFocus,
                viewport_generation,
            };
        }
        crate::logger::log(format!(
            "[video-audio] fullscreen music viewport focus requested fs_idx={} generation={viewport_generation}",
            runtime.fs_idx
        ));
    }

    #[cfg(windows)]
    pub(crate) fn observe_video_audio_music_viewport_focus(
        &mut self,
        viewport_id: egui::ViewportId,
        focused: Option<bool>,
    ) {
        let Some(runtime) = self.video_audio_mode_runtime else {
            return;
        };
        let super::VideoAudioPresenterPhase::ViewportHandoff {
            stage: super::VideoAudioViewportHandoffStage::AwaitingFocus,
            viewport_generation,
        } = runtime.presenter_phase
        else {
            return;
        };
        if viewport_id != self.fullscreen_viewport_id()
            || viewport_generation != self.fs_viewport_generation
            || self.viewer_presentation != ViewerPresentation::Fullscreen
            || self.video_audio_vst.is_some()
            || !self.video_audio_presenter_owner_matches(runtime.presenter_owner)
        {
            self.cancel_video_audio_viewport_handoff("focus_ack_identity_mismatch");
            return;
        }
        // eframe may report Some(false) for several frames after ViewportCommand::Focus. There is
        // no typed negative acknowledgement, so only exact Some(true) advances the handoff.
        if focused != Some(true) {
            return;
        }
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&runtime.fs_idx) {
            player.set_native_window_visible(false);
        }
        if let Some(current) = self.video_audio_mode_runtime.as_mut() {
            current.presenter_phase = super::VideoAudioPresenterPhase::HideRequested {
                after_hidden: super::VideoAudioAfterHidden::ContinueAudio,
            };
        }
        crate::logger::log(format!(
            "[video-audio] fullscreen music viewport focus acknowledged; requested presenter hide fs_idx={} generation={viewport_generation}",
            runtime.fs_idx
        ));
    }

    #[cfg(windows)]
    fn request_video_audio_presenter_hide_without_viewport_handoff(&mut self) {
        let Some(runtime) = self.video_audio_mode_runtime else {
            return;
        };
        if matches!(
            runtime.presenter_phase,
            super::VideoAudioPresenterPhase::SettledHidden
                | super::VideoAudioPresenterPhase::Exiting(_)
                | super::VideoAudioPresenterPhase::HideRequested { .. }
        ) {
            return;
        }
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&runtime.fs_idx) {
            player.set_native_window_visible(false);
        }
        if let Some(current) = self.video_audio_mode_runtime.as_mut() {
            current.presenter_phase = super::VideoAudioPresenterPhase::HideRequested {
                after_hidden: super::VideoAudioAfterHidden::ContinueAudio,
            };
        }
    }

    pub(crate) fn enter_video_audio_mode(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        source: VideoAudioEnterSource,
    ) -> VideoAudioEnterOutcome {
        #[cfg(test)]
        VIDEO_AUDIO_ENTER_REQUESTS_FOR_TEST
            .with(|requests| requests.borrow_mut().push((fs_idx, source)));
        log_video_audio_enter_request(source, fs_idx);
        let outcome = self.enter_video_audio_mode_inner(ctx, fs_idx);
        log_video_audio_enter_result(source, fs_idx, outcome);
        outcome
    }

    #[cfg(windows)]
    fn enter_video_audio_mode_inner(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
    ) -> VideoAudioEnterOutcome {
        if let Some(reason) = video_audio_enter_gate_rejection(VideoAudioEnterGate::AlreadyActive(
            self.video_audio_mode.is_some(),
        )) {
            return VideoAudioEnterOutcome::Rejected(reason);
        }
        // 動画アイテムのみ・現在フルスクリーンで開いている idx・borderless presenter 前提。
        if let Some(reason) =
            video_audio_enter_gate_rejection(VideoAudioEnterGate::ItemOrFullscreen {
                is_video: matches!(self.items.get(fs_idx), Some(GridItem::Video(_))),
                fullscreen_matches: self.fullscreen_idx == Some(fs_idx),
            })
        {
            return VideoAudioEnterOutcome::Rejected(reason);
        }
        // フルスクリーン / ウィンドウ内 (MainWindow) / 別ウィンドウ (F12 DetachedWindow) の
        // いずれでも使える。DetachedWindow は presenter child が detached viewport host に
        // ぶら下がるが、描画/backdrop/host-resync 経路は既に fs_music_view_active 述語を通して
        // 音楽ビューへ追随する (7e、docs §5.7.1)。ただし detached では下の entry_target 捕捉を
        // 必須にして、host 過渡フレームでの劣化 (exit fallback = 音切れ) を防ぐ。なお音声モード中の
        // F12 (presentation 切替) は hidden presenter の rebuild を伴うため gate off にしている
        // (ui_fullscreen.rs の handle_fs_key_input、Codex 7e 助言)。
        // placement switch / source-swap 進行中は presenter HWND が作り直される最中。ここで
        // detach すると `PlacementSwitched` / swap 完了イベントが届かず pending が stale 化して
        // owner/VST 同期が止まる (Codex 7d P2、docs §5.7.1「switch 中は entry block」)。
        //
        // presentation transition owner が Preparing / Ready / Committing の間も in-flight な
        // placement switch として扱い、音声モードへの入場をブロックする。detached host が未 ready の
        // まま音声モードへ入ると、後の reducer effect が hidden candidate を publish して
        // 「音声モードなのに動画が出る」ことがあるため。migration 完了後に再度 ♪/Z を押せば
        // 通常経路で音声モードへ入れる。
        let mode_switch = self.video_presentation_transition.is_transitioning();
        let source_swap = !mode_switch && self.native_video_source_swap_pending.is_some();
        let detached_host_switch =
            !mode_switch && !source_swap && self.detached_video_host_switch_pending();
        if let Some(reason) = video_audio_enter_gate_rejection(VideoAudioEnterGate::Transition {
            mode_switch,
            source_swap,
            detached_host_switch,
        }) {
            return VideoAudioEnterOutcome::Rejected(reason);
        }
        // presenter が実際に上がっている (HWND publish 済み) ことを確認する。まだ preparing の
        // 動画で音声モードに入るのは無意味なので弾く。
        let has_presenter = matches!(
            self.fs_cache.get(&fs_idx),
            Some(FsCacheEntry::Video { player, .. }) if player.native_presenter_hwnd() != 0
        );
        if let Some(reason) =
            video_audio_enter_gate_rejection(VideoAudioEnterGate::PresenterAvailable(has_presenter))
        {
            return VideoAudioEnterOutcome::Rejected(reason);
        }
        // 音声トラックが無い動画は音声モードにしても無音 + 空波形なので弾く (Codex 7d P3)。
        // info 未取得 (稀、presenter 起動済みなら通常取得済み) のときは許可する。
        let no_audio_track = matches!(
            self.fs_cache.get(&fs_idx),
            Some(FsCacheEntry::Video { player, .. }) if player.info().is_some_and(|i| !i.has_audio)
        );
        if let Some(reason) =
            video_audio_enter_gate_rejection(VideoAudioEnterGate::AudioTrackMissing(no_audio_track))
        {
            self.show_feedback_warning("この動画には音声トラックがありません".to_string());
            return VideoAudioEnterOutcome::Rejected(reason);
        }
        // exit で placement 復帰の判定に使う enter 時点の物理ターゲット (placement / rect /
        // owner_hwnd) を先に捕捉する。DetachedWindow では host HWND / client rect が取れない
        // 過渡フレーム (別ウィンドウ生成中 / host 未捕捉) がある。target が None のまま進むと
        // exit が fallback (detach+attach+seek = 短い音切れ) に劣化するので、detached では
        // target 確定を必須にして、取れなければ teardown 前に no-op で抜ける (Codex 7e 助言)。
        // Fullscreen / MainWindow は main_hwnd 前提なので通常 Some。
        let entry_target = self
            .native_video_target_for_presentation(self.viewer_presentation)
            .map(super::VideoAudioPhysicalTarget::from_tuple);
        if let Some(reason) =
            video_audio_enter_gate_rejection(VideoAudioEnterGate::DetachedEntryTarget {
                detached: matches!(self.viewer_presentation, ViewerPresentation::DetachedWindow),
                target_available: entry_target.is_some(),
            })
        {
            self.show_feedback_warning(
                "別ウィンドウの準備中です。少し待ってからもう一度お試しください".to_string(),
            );
            return VideoAudioEnterOutcome::Rejected(reason);
        }
        if self.video_zoom_state.take().is_some() {
            self.sync_native_video_zoom_state(fs_idx);
        }
        // ── VST/owner/HUD teardown (exit_music_vst_shell と同じ順序、presenter HWND 生存中に) ──
        self.dsp_bridge.set_existing_guis_owner_to_main();
        self.dsp_bridge.set_all_guis_visible(false);
        self.dsp_bridge.set_all_guis_topmost(false);
        self.show_vst3_manager = false;
        self.native_video_owner_synced_hwnd = 0;
        if self.settings.vst3_gui_visible {
            self.settings.vst3_gui_visible = false;
            self.settings.save();
        }
        self.dsp_bridge.set_hud_hwnd(0);
        self.dsp_bridge.unregister_fullscreen_owner();
        self.vst_geometry_tracker.clear();
        self.native_video_front_synced_hwnd = 0;
        self.native_video_front_last_raise = None;
        self.native_video_front_recover_after_external_foreground = false;
        // タイルモードは音声モードに無関係なので畳む。
        self.video_tile_mode_active = false;
        self.video_tile_state = None;
        self.video_tile_reopen_pending = false;
        self.video_tile_reopen_deadline = None;
        // ── hidden presenter 方式 (docs §5.7.0): presenter は drop せず「hide + デコード継続
        // (consume-and-hold)」にする。これで exit は show するだけで映像復帰でき、seek / audio
        // を触らないので音切れが起きない (現行 detach + re-attach + seek の弱点だった)。
        //
        // 上で捕捉した enter 時点の物理ターゲットを保存する。音声モード中に全画面⇔ウィンドウ⇔
        // 別ウィンドウを切り替えてから戻ったとき、これと現在ターゲットを比較して「そのまま show」か
        // 「SwitchPlacement で作り直し」かを選ぶ (Codex 案D)。
        self.reset_video_audio_side_panel_sessions(fs_idx);
        self.clear_native_video_mouse_seek_holds("video_audio_mode_enter");
        self.video_audio_mode = Some(fs_idx);
        // 診断ログの session 境界だけを再 arm する。入力判定・presenter 遷移には使わない。
        crate::ui_fullscreen::reset_video_audio_exit_key_diagnostic_rate();
        // 動画モードで追加/改名/削除したブックマークを音楽ビューへ確実に反映する (#6 修正)。
        // 動画側は video_bookmark_db + fullscreen_video_marker_cache を更新するが、音楽ビューの
        // music_bookmarks は別キャッシュ (music_bookmarks_loaded_for でゲート) なので、exit で
        // キャッシュを保持したまま動画側で書き換えると stale になる。enter でロード済みフラグを
        // 落として、次の draw_fs_music_view で DB から再ロードさせる。
        self.music_bookmarks_loaded_for = None;
        // presenter は drop しない。Fullscreen では fresh music viewport の既存
        // Visible+Focus が Some(true) を返すまで映像を残し、その後 hide を一度だけ要求する。
        // MainWindow / DetachedWindow は既存 surface 自体が入力 owner なので直ちに hide する。
        // pump が hidden を publish した後だけ SettledHidden とし、音声 routing は無改変で保つ。
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            player.set_media_visual_mode(music_core::MediaVisualMode::Music);
        }
        if !self.arm_video_audio_presenter_retirement(ctx, fs_idx, entry_target) {
            self.video_audio_mode = None;
            if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                player.set_media_visual_mode(music_core::MediaVisualMode::Video);
            }
            return VideoAudioEnterOutcome::Rejected(
                VideoAudioEnterRejectReason::PresenterUnavailable,
            );
        }
        ctx.request_repaint();
        VideoAudioEnterOutcome::Entered
    }

    /// 「動画→音声モード」を抜けて動画表示へ戻る (Inc 7 hidden presenter、docs §5.7.0)。
    /// presenter は enter で drop せず hide しただけなので、基本は **show するだけ**で映像復帰でき、
    /// seek / audio を触らない = **音切れ無し**。exit は非同期 (presenter の再表示を confirm する
    /// まで `video_audio_mode` を Some に保って音楽ビューを描き続け、`poll_video_audio_mode_runtime`
    /// が None に落とす。逆順だと 1 フレーム映像が出ない穴が空く = Codex Q4)。
    ///
    /// 分岐 (Codex 案D): enter 時点の物理ターゲット (placement / owner_hwnd) と現在ターゲットを
    /// 比較し、
    /// - **一致** → presenter を show するだけ (完全シームレス)。
    /// - **不一致** (音声モード中に全画面⇔ウィンドウを切り替えた) → `SwitchPlacement` で正しい
    ///   placement へ作り直して復帰 (source を保持するので音声は無中断、presenter 側 rebuild が
    ///   hold フレームで prime + show + hidden 解除)。
    /// - **ターゲット取得不可** (通常起きない) → 従来の detach + attach + seek に同期フォールバック。
    ///
    /// 比較は物理ターゲット `(placement, rect, owner)` の**フル tuple** で行う (Codex P3): 全画面⇔
    /// ウィンドウの往復だけでなく、同一 placement の rect 変化 (ウィンドウ resize / fullscreen の
    /// モニタ rect 変更) も検出して SwitchPlacement へ流す。SwitchPlacement の同一 placement resize
    /// 分岐も hidden 対応済み (rect 変更後に hold フレームで show + hidden 解除) なので、どちらの
    /// 変化でもシームレスに復帰できる。
    ///
    /// 呼び出し元 = 音楽ビュー上バーの「動画に戻る」ボタン (draw_music_top_bar、draw 中の直呼び)。
    #[cfg(windows)]
    pub(crate) fn exit_video_audio_mode(&mut self, ctx: &egui::Context, fs_idx: usize) {
        if self.video_audio_mode != Some(fs_idx) {
            crate::logger::log(format!(
                "[video-audio] exit fs_idx={fs_idx} ignored reason=audio_mode_mismatch current_video_audio_mode={:?}",
                self.video_audio_mode
            ));
            return;
        }
        // 既に exit 進行中なら二重起動しない (ボタンが複数フレーム描かれる間の連打対策)。
        if self.video_audio_exit_pending_active() {
            crate::logger::log(format!(
                "[video-audio] exit fs_idx={fs_idx} ignored reason=exit_pending"
            ));
            return;
        }
        // 音声モードの連続再生 EOF による source-swap 進行中は exit を受け付けない (Codex P2)。
        // この間は旧 player が既に外され新 player 未挿入で `fs_cache[fs_idx]` が無く、show /
        // SwitchPlacement の対象 presenter が pending 内に退避しているため、ここで exit すると
        // `poll_video_audio_mode_runtime` が player-gone で video_audio_mode を落としても、swap の
        // `audio_mode_after_swap=true` で completion がまた音声モードに戻す = exit が失われる。
        // swap 完了 (= 数百 ms) 後に再度ボタンを押せば通常経路で正しく動画表示へ戻れる。enter 側も
        // 同じ理由で swap 中は entry をブロックしている (対称)。
        if self.native_video_source_swap_pending.is_some() {
            crate::logger::log(format!(
                "[video-audio] exit fs_idx={fs_idx} ignored: source-swap in flight (retry after swap)"
            ));
            return;
        }
        let presenter_hidden = matches!(
            self.fs_cache.get(&fs_idx),
            Some(FsCacheEntry::Video { player, .. }) if player.native_presenter_hidden()
        );
        let phase = self
            .video_audio_mode_runtime
            .as_ref()
            .map(|runtime| runtime.presenter_phase);
        if !presenter_hidden
            && matches!(
                phase,
                Some(super::VideoAudioPresenterPhase::ViewportHandoff { .. })
                    | Some(super::VideoAudioPresenterPhase::HandoffCancelled)
                    | None
            )
        {
            // The fullscreen viewport never took ownership and no presenter hide was issued.
            // Returning to video is synchronous; queuing a show here would create a false
            // hidden->shown receipt and can race a hide that does not exist.
            if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                player.set_media_visual_mode(music_core::MediaVisualMode::Video);
            }
            self.reset_video_audio_side_panel_sessions(fs_idx);
            self.video_audio_mode = None;
            self.video_audio_mode_runtime = None;
            ctx.request_repaint();
            crate::logger::log(format!(
                "[video-audio] exit fs_idx={fs_idx}: viewport handoff cancelled before presenter hide"
            ));
            return;
        }
        if !presenter_hidden
            && matches!(
                phase,
                Some(super::VideoAudioPresenterPhase::HideRequested {
                    after_hidden: super::VideoAudioAfterHidden::ContinueAudio
                })
            )
        {
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(400);
            if let Some(runtime) = self.video_audio_mode_runtime.as_mut() {
                runtime.presenter_phase = super::VideoAudioPresenterPhase::HideRequested {
                    after_hidden: super::VideoAudioAfterHidden::ExitToVideo { deadline },
                };
            }
            ctx.request_repaint();
            crate::logger::log(format!(
                "[video-audio] exit fs_idx={fs_idx}: waiting for requested hide before show"
            ));
            return;
        }
        self.begin_video_audio_mode_exit_after_hidden(ctx, fs_idx);
    }

    #[cfg(windows)]
    fn begin_video_audio_mode_exit_after_hidden(&mut self, ctx: &egui::Context, fs_idx: usize) {
        if self.video_audio_mode_runtime.is_none() {
            self.exit_video_audio_mode_fallback(ctx, fs_idx);
            return;
        }
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            player.set_media_visual_mode(music_core::MediaVisualMode::Video);
        }
        self.reset_video_audio_side_panel_sessions(fs_idx);
        let entry_target = self
            .video_audio_mode_runtime
            .as_ref()
            .and_then(|runtime| runtime.entry_target);
        let cur_target = self
            .native_video_target_for_presentation(self.viewer_presentation)
            .map(super::VideoAudioPhysicalTarget::from_tuple);
        let placement_matches = match (cur_target, entry_target) {
            (Some(current), Some(entry)) => current.same_target(entry),
            _ => false,
        };
        let pending = if placement_matches {
            if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                player.set_native_window_visible(true);
            }
            crate::logger::log(format!(
                "[video-audio] exit fs_idx={fs_idx}: fast show (placement unchanged)"
            ));
            super::VideoAudioExitPending {
                fs_idx,
                deadline: std::time::Instant::now() + std::time::Duration::from_millis(400),
                saw_hidden: true,
            }
        } else if cur_target.is_some() {
            self.switch_native_video_viewer_presentation(self.viewer_presentation, true);
            crate::logger::log(format!(
                "[video-audio] exit fs_idx={fs_idx}: placement changed, re-placing via SwitchPlacement"
            ));
            super::VideoAudioExitPending {
                fs_idx,
                deadline: std::time::Instant::now() + std::time::Duration::from_millis(1200),
                saw_hidden: true,
            }
        } else {
            crate::logger::log(format!(
                "[video-audio] exit fs_idx={fs_idx}: target unavailable, fallback detach+attach+seek"
            ));
            self.exit_video_audio_mode_fallback(ctx, fs_idx);
            return;
        };
        if let Some(runtime) = self.video_audio_mode_runtime.as_mut() {
            runtime.presenter_phase = super::VideoAudioPresenterPhase::Exiting(pending);
        }
        ctx.request_repaint();
    }

    /// fullscreen viewport focus handoff、presenter hide commit、動画復帰を 1 owner でポーリングする。
    #[cfg(windows)]
    pub(super) fn poll_video_audio_mode_runtime(&mut self, ctx: &egui::Context) {
        let Some(runtime) = self.video_audio_mode_runtime else {
            return;
        };
        // source swap は native output を pending owner へ移しており、completion が runtime を
        // 新しい source identity で再構築する。途中の player-gone を terminal と誤認しない。
        if self.native_video_source_swap_pending.is_some() {
            return;
        }
        if self.video_audio_mode != Some(runtime.fs_idx) {
            self.video_audio_mode_runtime = None;
            return;
        }
        let (player_present, hidden) = match self.fs_cache.get(&runtime.fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => (true, player.native_presenter_hidden()),
            _ => (false, false),
        };
        if !player_present {
            self.video_audio_mode = None;
            self.video_audio_mode_runtime = None;
            if let Some(request_id) = self.video_presentation_transition.request_id() {
                self.video_presentation_transition
                    .dispatch(super::PresentationTransitionEvent::NativeFailed { request_id });
            }
            ctx.request_repaint();
            return;
        }
        match runtime.presenter_phase {
            super::VideoAudioPresenterPhase::ViewportHandoff { .. } => {
                if !self.video_audio_presenter_owner_matches(runtime.presenter_owner)
                    || self.viewer_presentation != ViewerPresentation::Fullscreen
                    || self.video_audio_vst.is_some()
                {
                    self.cancel_video_audio_viewport_handoff("poll_identity_or_lifecycle_mismatch");
                }
            }
            super::VideoAudioPresenterPhase::HideRequested { after_hidden } => {
                if !self.video_audio_presenter_owner_matches(runtime.presenter_owner) {
                    if matches!(
                        after_hidden,
                        super::VideoAudioAfterHidden::ExitToVideo { .. }
                    ) {
                        self.exit_video_audio_mode_fallback(ctx, runtime.fs_idx);
                    } else if let Some(current) = self.video_audio_mode_runtime.as_mut() {
                        current.presenter_phase = super::VideoAudioPresenterPhase::HandoffCancelled;
                    }
                    return;
                }
                if hidden {
                    match after_hidden {
                        super::VideoAudioAfterHidden::ContinueAudio => {
                            if let Some(current) = self.video_audio_mode_runtime.as_mut() {
                                current.presenter_phase =
                                    super::VideoAudioPresenterPhase::SettledHidden;
                            }
                        }
                        super::VideoAudioAfterHidden::ExitToVideo { .. } => {
                            self.begin_video_audio_mode_exit_after_hidden(ctx, runtime.fs_idx);
                        }
                    }
                } else if let super::VideoAudioAfterHidden::ExitToVideo { deadline } = after_hidden
                {
                    if std::time::Instant::now() >= deadline {
                        crate::logger::log(format!(
                            "[video-audio] exit fs_idx={} timed out waiting for hide; falling back",
                            runtime.fs_idx
                        ));
                        self.exit_video_audio_mode_fallback(ctx, runtime.fs_idx);
                    } else {
                        ctx.request_repaint();
                    }
                }
            }
            super::VideoAudioPresenterPhase::Exiting(mut pending) => {
                if hidden && !pending.saw_hidden {
                    pending.saw_hidden = true;
                    if let Some(current) = self.video_audio_mode_runtime.as_mut() {
                        current.presenter_phase = super::VideoAudioPresenterPhase::Exiting(pending);
                    }
                }
                if pending.saw_hidden && !hidden {
                    self.video_audio_mode = None;
                    self.video_audio_mode_runtime = None;
                    ctx.request_repaint();
                    crate::logger::log(format!(
                        "[video-audio] exit fs_idx={} complete (presenter shown)",
                        pending.fs_idx
                    ));
                } else if std::time::Instant::now() >= pending.deadline {
                    crate::logger::log(format!(
                        "[video-audio] exit fs_idx={} timed out; falling back to detach+attach+seek",
                        pending.fs_idx
                    ));
                    self.exit_video_audio_mode_fallback(ctx, pending.fs_idx);
                } else {
                    ctx.request_repaint();
                }
            }
            super::VideoAudioPresenterPhase::SettledHidden
            | super::VideoAudioPresenterPhase::HandoffCancelled => {}
        }
    }

    /// 音声モード exit のフォールバック (placement ターゲット不可 / presenter 無応答時)。旧
    /// detach 方式と同じく presenter を drop → 現在 presentation で attach → 現在位置へ seek して
    /// 映像復帰する。**この経路だけ seek が audio buffer を flush するので短い音切れが起き得る**が、
    /// 通常経路 (hidden show / SwitchPlacement) はシームレスで、これは異常時の保険。
    #[cfg(windows)]
    fn exit_video_audio_mode_fallback(&mut self, ctx: &egui::Context, fs_idx: usize) {
        self.video_audio_mode = None;
        self.video_audio_mode_runtime = None;
        // フォールバックは presenter を drop → 新規 attach するので、進行中の SwitchPlacement
        // (exit-mismatch 経路が張った pending) が居ても PlacementSwitched は届かない。stale pending
        // を明示クリアして owner/availability 同期が固まらないようにする (Codex P2)。
        if let Some(request_id) = self.video_presentation_transition.request_id() {
            self.video_presentation_transition
                .dispatch(super::PresentationTransitionEvent::NativeFailed { request_id });
        }
        let presentation = self.viewer_presentation;
        let target = self.native_video_target_for_presentation(presentation);
        let config = target.and_then(|(placement, rect, owner_hwnd)| {
            let file_name = match self.items.get(fs_idx) {
                Some(GridItem::Video(path)) => path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("video")
                    .to_string(),
                _ => "video".to_string(),
            };
            super::native_video_presenter_config(
                owner_hwnd,
                rect,
                placement,
                true,
                self.window_visible,
                file_name,
                self.video_perf_overlay_visible,
                false,
                self.settings.vst3_enabled,
                self.checked.contains(&fs_idx),
                self.settings.ui_scale_factor,
                self.settings.text_contrast,
                self.settings.ui_font.clone(),
                self.settings.fullscreen_cursor_hide_delay_secs,
                Some(self.dsp_bridge.editor_ui_snapshot()),
                self.main_hwnd.unwrap_or(0) as u64,
                self.creative_lut_library.video_snapshot(
                    &self.settings.creative_luts,
                    &self.settings.video_adjustments,
                    &self.settings.video_preset_slots,
                ),
                self.settings.video_scale_filter,
                self.settings.video_downscale_smoothing_percent,
                self.settings.video_anime4k_budget,
                self.settings.fullscreen_video_margin_color,
                self.native_chrome_snapshot(fs_idx),
                false,
            )
            .map(|mut config| {
                config.user_rotation = self.video_user_rotation_for_idx(fs_idx);
                self.initialize_native_display_color_config(config)
            })
        });
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get_mut(&fs_idx) {
            player.set_media_visual_mode(music_core::MediaVisualMode::Video);
            let pos = player.position().max(0.0);
            let _ = player.take_native_output();
            player.seek(
                pos,
                crate::video::SeekPlayback::StartPlayback,
                crate::video::SeekOrigin::Internal(crate::video::InternalContinuation::Transport),
            );
            if let Some(config) = config {
                match player.attach_native_output_from_config(config) {
                    Ok(()) => {
                        crate::logger::log(format!(
                            "[video-audio] fallback exit fs_idx={fs_idx}: re-attached presenter, seek={pos:.3}"
                        ));
                    }
                    Err(err) => {
                        crate::logger::log(format!(
                            "[video-audio] fallback exit re-attach failed fs_idx={fs_idx}: {err}"
                        ));
                        self.show_feedback_warning(format!("動画表示に戻れませんでした: {err}"));
                    }
                }
            } else {
                crate::logger::log(format!(
                    "[video-audio] fallback exit fs_idx={fs_idx}: presenter target unavailable"
                ));
            }
        }
        ctx.request_repaint();
    }

    /// VST ホストの GUI/owner/HUD 後始末だけを行う (presenter の re-hide と `video_audio_vst` の
    /// clear は**しない**)。`exit_video_audio_vst` (通常離脱、re-hide 付き) と `tick_video_audio_vst`
    /// の mismatch フォールバック (presenter は遷移先経路が扱うので re-hide しない) で共有する
    /// (Codex P2: どちらの経路でも GUI を確実に畳んで孤児 editor / topmost 残留を防ぐ)。
    #[cfg(windows)]
    fn teardown_video_audio_vst_gui(&mut self) {
        // GUI を main へ戻して隠す (close_fullscreen / exit_music_vst_shell と同じ順序)。
        self.dsp_bridge.set_existing_guis_owner_to_main();
        self.dsp_bridge.set_all_guis_visible(false);
        self.dsp_bridge.set_all_guis_topmost(false);
        self.show_vst3_manager = false;
        self.native_video_owner_synced_hwnd = 0;
        if self.settings.vst3_gui_visible {
            self.settings.vst3_gui_visible = false;
            self.settings.save();
        }
        self.dsp_bridge.set_hud_hwnd(0);
        self.dsp_bridge.unregister_fullscreen_owner();
        self.vst_geometry_tracker.clear();
        self.native_video_front_synced_hwnd = 0;
        self.native_video_front_last_raise = None;
        self.native_video_front_recover_after_external_foreground = false;
    }

    /// 「動画→音声モード」で VST プラグイン GUI を出す (7e、approach A = 映像プレゼンター流用)。
    /// 音声モードでは presenter が hide されていて VST エディタ窓 (presenter owner) を出せないので、
    /// presenter を **un-hide** して VST ホストにする (映像は GUI の背後に見える = ユーザー選択)。
    /// presenter は drop せず、`exit_video_audio_vst` の re-hide で音声モード (波形) へ戻れる。
    /// VST チェーン (プラグイン/パラメータ) は app グローバル `dsp_bridge` 共有なので音への効果は
    /// 元から引き継がれ、ここは GUI 表示だけを司る。GUI 表示自体は owner 登録を待って
    /// `tick_video_audio_vst` が行う (早いと editor が main HWND に生成される、§5.9)。
    /// 呼び出し元 = 音楽ビュー上バーの VST ボタン (`draw_music_top_bar`、draw 中の直呼び)。
    #[cfg(windows)]
    pub(crate) fn enter_video_audio_vst(&mut self, ctx: &egui::Context, fs_idx: usize) {
        if self.video_audio_vst.is_some() {
            return;
        }
        // 音声モードにトグルした当該動画で・フルスクリーン表示中のみ。
        if self.video_audio_mode != Some(fs_idx) || self.fullscreen_idx != Some(fs_idx) {
            return;
        }
        // 「動画に戻る」exit の非同期完了待ち中は presenter が show/SwitchPlacement 進行中なので拒否。
        if self.video_audio_exit_pending_active() {
            return;
        }
        // VST owner/HUD 機構は OFF モードのメイン fullscreen 前提。detached / 複数
        // ウィンドウ mode ではチェーン処理だけを共有し、GUI は開かない。
        if !self.vst3_playback_ui_context_is_main_fullscreen() {
            self.show_feedback_warning(
                "VST はメインウィンドウのフルスクリーンでのみ使用できます".to_string(),
            );
            return;
        }
        if !self.settings.vst3_enabled
            || !matches!(
                self.dsp_bridge.state(),
                crate::video::dsp::DspState::Enabled
            )
        {
            self.show_feedback_warning("VST3 が有効ではありません".to_string());
            return;
        }
        // presenter が上がっている (HWND publish 済み) こと。音声モードなら通常 hidden で存在する。
        let has_presenter = matches!(
            self.fs_cache.get(&fs_idx),
            Some(FsCacheEntry::Video { player, .. }) if player.native_presenter_hwnd() != 0
        );
        if !has_presenter {
            return;
        }
        // presenter を un-hide して VST ホストにする (consume-and-hold 解除、映像は GUI の背後に
        // 見える)。音声スレッドは無改変なので音切れなし。
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            player.set_native_window_visible(true);
        }
        if let Some(runtime) = self.video_audio_mode_runtime.as_mut() {
            runtime.presenter_phase = super::VideoAudioPresenterPhase::HandoffCancelled;
        }
        self.video_audio_vst = Some(super::VideoAudioVstState {
            fs_idx,
            phase: super::VideoAudioVstPhase::Opening,
        });
        // owner 登録 → GUI 表示は tick_video_audio_vst が担う。一時停止中はアイドルで repaint が
        // 来ないので明示的に起こす (tick も pending 中は継続 repaint)。
        ctx.request_repaint();
        crate::logger::log(format!(
            "[video-audio-vst] entered VST host (un-hid presenter) for fs_idx={fs_idx}"
        ));
    }

    /// VST ホストの per-frame 駆動 (7e)。**`ensure_native_video_front` の後**に呼ぶ。presenter HWND
    /// が fullscreen owner 登録済み (`native_video_front_synced_hwnd==hwnd`) になったらプラグイン
    /// GUI を表示 + topmost にして `show_vst3_manager` を立てる (owner 登録前だと editor が main
    /// HWND に生成される、§5.9)。bridge 死亡 / VST 無効化 / フルスクリーン離脱 / presenter 消失を
    /// 検出したら VST ホストを畳む (`tick_music_vst_shell` と同じ遅延ラッチ + guard 構造)。
    #[cfg(windows)]
    pub(crate) fn tick_video_audio_vst(&mut self, ctx: &egui::Context) {
        if !self
            .video_presentation_transition
            .z_order_recovery_permitted()
        {
            return;
        }
        let Some(state) = self.video_audio_vst else {
            return;
        };
        let fs_idx = state.fs_idx;
        // 音声モードから外れた / フルスクリーンでなくなった (別経路が既に video_audio_mode を落とした
        // 稀ケース): presenter は遷移先経路が扱うので re-hide はしないが、GUI 後始末は必ず行って
        // 孤児 editor を残さない (Codex P2)。
        if self.video_audio_mode != Some(fs_idx) || self.fullscreen_idx != Some(fs_idx) {
            self.teardown_video_audio_vst_gui();
            self.video_audio_vst = None;
            return;
        }
        // presenter HWND は Active 早期 return より前に取得して、Active 中に presenter が消えた
        // (close/evict) ケースも畳めるようにする (Codex P2)。
        let hwnd = match self.fs_cache.get(&fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => player.native_presenter_hwnd(),
            _ => 0,
        };
        // bridge 死亡 / VST 無効化 / 非フルスクリーン化 / presenter 消失: VST ホストを畳んで波形
        // ビューへ戻す (Codex P2)。
        if !self.settings.vst3_enabled
            || !matches!(
                self.dsp_bridge.state(),
                crate::video::dsp::DspState::Enabled
            )
            || !matches!(self.viewer_presentation, ViewerPresentation::Fullscreen)
            || hwnd == 0
        {
            self.exit_video_audio_vst(ctx, fs_idx);
            return;
        }
        if matches!(state.phase, super::VideoAudioVstPhase::Active) {
            return;
        }
        // owner 登録済みを待つ (ensure_native_video_front が synced=hwnd + register_fullscreen_owner)。
        // まだなら pending 継続 (一時停止中でも次フレームを起こして polling する、Codex Medium)。
        if self.native_video_front_synced_hwnd != hwnd {
            ctx.request_repaint();
            return;
        }
        self.dsp_bridge.set_existing_guis_owner_to_hwnd(hwnd);
        self.native_video_owner_synced_hwnd = hwnd;
        self.show_vst3_manager = true;
        self.dsp_bridge.set_all_guis_topmost(true);
        std::sync::Arc::clone(&self.dsp_bridge).set_all_guis_visible_async(true);
        if !self.settings.vst3_gui_visible {
            self.settings.vst3_gui_visible = true;
            self.settings.save();
        }
        if let Some(s) = self.video_audio_vst.as_mut() {
            s.phase = super::VideoAudioVstPhase::Active;
        }
        crate::logger::log(format!(
            "[video-audio-vst] activated VST GUIs for fs_idx={fs_idx} hwnd=0x{hwnd:x}"
        ));
    }

    /// VST ホストを畳んで「動画→音声モード」(波形ビュー) へ戻す (7e)。presenter は **drop せず
    /// re-hide** して consume-and-hold へ戻す (音声無中断)。GUI を main へ re-owner + hide し
    /// (dying HWND に owner された孤児窓を防ぐ)、owner/HUD 登録を明示クリアする。冪等
    /// (VST ホスト未在なら no-op)。呼び出し元 = native HUD の VST/♪/ウィンドウ切替/Esc/Z、
    /// bridge 死亡・非フルスクリーン化・presenter 消失時の tick からのフォールバック。
    #[cfg(windows)]
    pub(crate) fn exit_video_audio_vst(&mut self, ctx: &egui::Context, fs_idx: usize) {
        if self.video_audio_vst.as_ref().map(|s| s.fs_idx) != Some(fs_idx) {
            return;
        }
        // GUI/owner/HUD を畳む (tick の mismatch フォールバックと共有)。
        self.teardown_video_audio_vst_gui();
        self.video_audio_vst = None;
        // Fullscreen は VST GUI の re-owner/hide で foreground が一時的に main へ戻り得る。
        // presenter をそこで隠さず、fresh music viewport の既存 Visible+Focus が exact
        // Some(true) を返してから retire する。MainWindow/Detached は viewport handoff を
        // 必要としないので helper 内で直ちに hide を要求する。
        self.rearm_video_audio_presenter_retirement(ctx, fs_idx);
        ctx.request_repaint();
        crate::logger::log(format!(
            "[video-audio-vst] exited VST host (re-armed presenter retirement) for fs_idx={fs_idx}"
        ));
    }

    #[cfg(windows)]
    pub(super) fn set_native_video_vst3_panel_visible(&mut self, visible: bool) {
        self.show_vst3_manager = visible;
    }

    #[cfg(windows)]
    pub(super) fn set_native_video_vst3_compact(&mut self, compact: bool) {
        if self.settings.vst3_video_compact == compact {
            return;
        }
        self.settings.vst3_video_compact = compact;
        self.settings.save();
    }

    #[cfg(windows)]
    pub(super) fn set_native_video_vst3_panel_pos(&mut self, pos: [f32; 2]) {
        if !pos[0].is_finite() || !pos[1].is_finite() {
            return;
        }
        let changed = self
            .settings
            .vst3_panel_pos
            .map(|prev| {
                let dx = prev[0] - pos[0];
                let dy = prev[1] - pos[1];
                dx * dx + dy * dy > 0.25
            })
            .unwrap_or(true);
        if !changed {
            return;
        }
        self.settings.vst3_panel_pos = Some(pos);
        self.settings.save();
    }

    #[cfg(windows)]
    pub(super) fn show_native_video_vst3_slot_gui(&mut self, idx: usize, path: String) {
        std::sync::Arc::clone(&self.dsp_bridge).show_slot_gui_async(idx);
        let mut changed = !self.settings.vst3_gui_visible;
        self.settings.vst3_gui_visible = true;
        if let Some(entry) = self.find_vst3_entry_mut(&path)
            && entry.user_hidden
        {
            entry.user_hidden = false;
            changed = true;
        }
        if changed {
            self.settings.save();
        }
    }

    #[cfg(windows)]
    pub(super) fn hide_native_video_vst3_slot_gui(&mut self, idx: usize, path: String) {
        self.dsp_bridge.user_hide_slot_gui(idx);
        if let Some(entry) = self.find_vst3_entry_mut(&path)
            && !entry.user_hidden
        {
            entry.user_hidden = true;
            self.settings.save();
        }
    }

    #[cfg(windows)]
    pub(super) fn set_native_video_vst3_slot_bypass(
        &mut self,
        idx: usize,
        path: String,
        bypass: bool,
    ) {
        self.dsp_bridge.set_bypass(idx, bypass);
        if let Some(entry) = self.find_vst3_entry_mut(&path)
            && entry.bypass != bypass
        {
            entry.bypass = bypass;
            self.settings.save();
        }
    }

    #[cfg(windows)]
    pub(crate) fn show_native_video_overlay_toast(&self, text: String, centered: bool) {
        self.show_native_video_feedback(
            text,
            centered,
            crate::feedback::FeedbackKind::Info,
            crate::feedback::FeedbackTiming::Seconds(if centered { 2.5 } else { 1.8 }),
        );
    }

    #[cfg(windows)]
    pub(crate) fn show_native_video_overlay_warning(&self, text: String, centered: bool) {
        self.show_native_video_feedback(
            text,
            centered,
            crate::feedback::FeedbackKind::Warning,
            crate::feedback::FeedbackTiming::Seconds(if centered { 2.5 } else { 1.8 }),
        );
    }

    #[cfg(windows)]
    fn show_native_video_feedback(
        &self,
        text: String,
        centered: bool,
        kind: crate::feedback::FeedbackKind,
        timing: crate::feedback::FeedbackTiming,
    ) {
        let resolved = crate::feedback::resolve_timing(
            self.settings.notification_duration,
            kind,
            &text,
            timing,
        );
        self.publish_native_video_overlay_toast(text, centered, resolved);
    }

    /// Transport only: the caller has already resolved the duration. Never apply policy here.
    #[cfg(windows)]
    pub(crate) fn publish_native_video_overlay_toast(
        &self,
        text: String,
        centered: bool,
        resolved: crate::feedback::ResolvedFeedbackTiming,
    ) -> NativeVideoToastDelivery {
        let result = match self.fullscreen_idx {
            None => NativeVideoToastDelivery::NoFullscreenIndex,
            Some(fs_idx) => match self.fs_cache.get(&fs_idx) {
                Some(FsCacheEntry::Video { player, .. }) => match player.show_native_overlay_toast(
                    text,
                    centered,
                    crate::feedback::FeedbackKind::Info,
                    Some(resolved),
                ) {
                    crate::video::NativeOverlayToastDelivery::Queued => {
                        NativeVideoToastDelivery::Queued
                    }
                    crate::video::NativeOverlayToastDelivery::NoNativeOutput => {
                        NativeVideoToastDelivery::NoNativeOutput
                    }
                    crate::video::NativeOverlayToastDelivery::QueueFull => {
                        NativeVideoToastDelivery::QueueFull
                    }
                    crate::video::NativeOverlayToastDelivery::OutputClosed => {
                        NativeVideoToastDelivery::OutputClosed
                    }
                },
                _ => NativeVideoToastDelivery::CacheNotVideo,
            },
        };
        let fullscreen_item_is_video = self
            .fullscreen_idx
            .and_then(|idx| self.items.get(idx))
            .is_some_and(|item| matches!(item, GridItem::Video(_)));
        if native_video_toast_delivery_needs_log(result, fullscreen_item_is_video) {
            crate::logger::log(&format!(
                "[native-toast] app_delivery={result:?} fullscreen_idx={:?}",
                self.fullscreen_idx,
            ));
        }
        result
    }

    #[cfg(windows)]
    /// リング HUD を **mount 中の context の**フルスクリーン動画へ渡す。
    /// player に届いた idx と、output へ変更を送ったかを返す (同値でも到達は Some)。
    ///
    /// `fullscreen_idx` も `fs_cache` も context ごとなので、この setter は mount している
    /// 窓の player にしか届かない。届かなかったことを黙って捨てていたので、別の窓で終了処理を
    /// 走らせるとリングを開いた窓の HUD が残ったままになっていた (v3.5.0 レビュー T02)。
    /// 呼び出し側が届いたかを確かめられるように、答えを返す。
    pub(crate) fn set_native_video_ring_picker_overlay(
        &self,
        overlay: Option<crate::video::native_presenter::NativeOverlayRingPicker>,
    ) -> Option<(usize, bool)> {
        let fs_idx = self.fullscreen_idx?;
        let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) else {
            return None;
        };
        let changed = player.set_native_ring_picker_overlay(overlay);
        Some((fs_idx, changed))
    }

    #[cfg(windows)]
    pub(crate) fn set_native_video_ring_guide_overlay(
        &self,
        overlay: Option<crate::video::native_presenter::NativeOverlayRingGuide>,
    ) -> bool {
        let Some(fs_idx) = self.fullscreen_idx else {
            return false;
        };
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            return player.set_native_ring_guide_overlay(overlay);
        }
        false
    }

    /// ←→ ホットキーの相対シーク。先頭 / 末尾に達してシークが発行されなかった
    /// 場合 (= `seek_relative` が `AtStart` / `AtEnd` を返した場合) は、
    /// overlay トーストで「動画先頭です」「動画末尾です」と通知する。
    /// 末尾でシークを発行すると decoder が target 付近のフレームを返せず
    /// 「シーク中...」表示が固着するため、ここでシーク自体を抑止している。
    #[cfg(windows)]
    pub(crate) fn native_video_seek_relative_with_hint(&mut self, fs_idx: usize, delta_secs: f64) {
        let outcome = match self.fs_cache.get(&fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => player.seek_relative(
                delta_secs,
                crate::video::SeekPlayback::PreserveIntent,
                crate::video::SeekOrigin::User,
            ),
            _ => return,
        };
        let hint = match outcome {
            crate::video::RelativeSeekOutcome::Seeked => {
                self.maybe_start_normalize_scan_for_play_intent(fs_idx);
                return;
            }
            crate::video::RelativeSeekOutcome::AtStart => "動画先頭です",
            crate::video::RelativeSeekOutcome::AtEnd => "動画末尾です",
        };
        // ←→ 押しっぱなしの間は repeat ごとに re-show されて表示が維持され、
        // キーを離すと linger 経過 (700ms) で早めに消える。通常トーストの
        // 既定値 (2.5s) のままだとキーを離した後も長く残り続けて煩わしい。
        self.show_native_video_feedback(
            hint.to_string(),
            true,
            crate::feedback::FeedbackKind::Info,
            crate::feedback::FeedbackTiming::Immediate(0.7),
        );
    }

    #[cfg(windows)]
    pub(crate) fn native_boundary_hint_text(hint: crate::ui_fullscreen::FsBoundaryHint) -> String {
        match hint {
            crate::ui_fullscreen::FsBoundaryHint::Edge { scope, at_end, .. } => {
                if scope == crate::ui_fullscreen::FsBoundaryEdgeScope::ListOrder {
                    return scope.title(at_end).to_string();
                }
                let body = if at_end {
                    "[Ctrl]+[↓] ツリー順で次へ"
                } else {
                    "[Ctrl]+[↑] ツリー順で前へ"
                };
                format!("{}  {}", scope.title(at_end), body)
            }
            crate::ui_fullscreen::FsBoundaryHint::NoImageFolder { forward, .. } => {
                if forward {
                    "次の画像・動画フォルダが見つかりません".to_string()
                } else {
                    "前の画像・動画フォルダが見つかりません".to_string()
                }
            }
            crate::ui_fullscreen::FsBoundaryHint::NoSiblingFolder { forward, .. } => {
                if forward {
                    "次の兄弟フォルダはありません".to_string()
                } else {
                    "前の兄弟フォルダはありません".to_string()
                }
            }
            crate::ui_fullscreen::FsBoundaryHint::SearchEnd { forward, .. } => {
                if forward {
                    "これ以上先の検索結果はありません".to_string()
                } else {
                    "これ以上前の検索結果はありません".to_string()
                }
            }
            crate::ui_fullscreen::FsBoundaryHint::NavNoOp { reason, .. } => {
                Self::nav_noop_title(reason).to_string()
            }
        }
    }

    #[cfg(windows)]
    pub(super) fn show_native_video_boundary_hint_overlay(
        &self,
        hint: crate::ui_fullscreen::FsBoundaryHint,
    ) {
        if crate::ui_fullscreen::fullscreen_boundary_hint_visible(
            self.settings.fullscreen_boundary_notice_visible,
            hint,
        ) {
            self.show_native_video_feedback(
                Self::native_boundary_hint_text(hint),
                true,
                crate::feedback::FeedbackKind::Info,
                crate::feedback::FeedbackTiming::Immediate(2.5),
            );
        }
    }

    #[cfg(windows)]
    pub(super) fn navigate_native_video_fullscreen(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        base_delta: i32,
    ) {
        self.try_navigate_native_video_fullscreen(ctx, fs_idx, base_delta);
    }

    fn try_navigate_native_video_fullscreen(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        base_delta: i32,
    ) -> bool {
        if base_delta != 0
            && self.settings.fullscreen_manual_nav_end_action()
                == crate::settings::FsManualNavEndAction::AdvanceFolder
            && self.fullscreen_folder_navigation_in_progress()
        {
            self.note_fullscreen_nav_request_dropped();
            crate::logger::log("[NAV] native page input dropped during context navigation");
            return false;
        }
        if !self.native_video_target_admission_allowed(NativeVideoTargetAdmission::NewInput) {
            return false;
        }
        // tile/fast swap pending 中はナビを即時実行できないが、silent drop すると
        // 「ホイール / 前-次項目ボタンが反応しない」体感バグになる (実機 fb 2026-05-26)。
        // 最新 delta を deferred フィールドに格納し、swap 完了後の polling で drain する
        // (`maybe_apply_deferred_native_video_nav` 参照)。most-recent-wins。
        if self.video_tile_swap_pending.is_some() || self.native_video_fast_swap_pending.is_some() {
            if base_delta != 0 {
                self.cancel_rating_membership_restore();
            }
            if self.start_collection_manual_navigation(
                ctx,
                fs_idx,
                base_delta,
                crate::app::ManualMediaNavigationLanding::NativeVideo,
                self.manual_nav_wrap_enabled(),
            ) {
                return true;
            }
            self.native_video_deferred_nav_delta = Some(base_delta);
            return true;
        }
        // `fs_nav_is_locked()` は video swap だけでなく Ctrl+↑↓ などのフルスクリーン
        // 横断ナビゲーション (= フォルダ移動) でも true になる。この場合 lock 解除後の
        // `fullscreen_idx` は別フォルダ / 非動画アイテムを指している可能性があり、
        // deferred delta を後追い適用すると予期せぬ 1 アイテム移動が発火しうる
        // (Codex 第 8 P2 指摘)。defer せず silent return に留める。
        if self.fs_nav_is_locked() {
            return false;
        }
        if base_delta != 0 {
            self.cancel_rating_membership_restore();
        }
        if !self.video_tile_mode_active {
            self.cancel_stale_video_tile_reopen(Some(fs_idx), "wheel-navigation");
        }
        // A collection root may have changed while the currently installed order still reports a
        // boundary. Resolve every step from the actor's latest prepared order before consulting
        // the old page-nav boundary.
        if self.start_collection_manual_navigation(
            ctx,
            fs_idx,
            base_delta,
            crate::app::ManualMediaNavigationLanding::NativeVideo,
            self.manual_nav_wrap_enabled(),
        ) {
            return true;
        }
        let display_order = self.current_reader_order().to_vec();
        let page_nav = self.spread_page_nav(base_delta);
        let (nav_delta, wrap) = match page_nav {
            crate::ui_fullscreen::FsPageNav::None => return false,
            crate::ui_fullscreen::FsPageNav::Delta(delta) => {
                (delta, self.manual_nav_wrap_enabled())
            }
            crate::ui_fullscreen::FsPageNav::Wrap(target) => {
                (if target.forward { 1 } else { -1 }, true)
            }
            crate::ui_fullscreen::FsPageNav::Target(target) => (
                crate::ui_fullscreen::navigable_delta_between(
                    &self.items,
                    &display_order,
                    fs_idx,
                    target,
                )
                .unwrap_or(base_delta),
                self.manual_nav_wrap_enabled(),
            ),
            crate::ui_fullscreen::FsPageNav::Boundary { at_end } => {
                return self.finish_manual_page_navigation_at_edge(ctx, fs_idx, at_end, true);
            }
            // 分割中の移動。ここに来るのは動画 / 音声を表示しているときで、動画は
            // 分割されないので同じページ内の左右移動にはならない。念のため塞ぐ。
            crate::ui_fullscreen::FsPageNav::Split(step) if step.source_idx == fs_idx => {
                return false;
            }
            crate::ui_fullscreen::FsPageNav::Split(step) => {
                // 左右は着地側が決めるので、ここでは元ページまでの距離だけ見る。
                (
                    crate::ui_fullscreen::navigable_delta_between(
                        &self.items,
                        &display_order,
                        fs_idx,
                        step.source_idx,
                    )
                    .unwrap_or(base_delta),
                    self.manual_nav_wrap_enabled(),
                )
            }
        };
        self.start_manual_media_navigation(
            ctx,
            &display_order,
            fs_idx,
            nav_delta,
            wrap,
            "native_media_window_manual",
            crate::app::ManualMediaNavigationLanding::NativeVideo,
        );
        true
    }

    /// `poll_native_video_fast_swap` / `poll_video_tile_swap_pending` が pending を
    /// クリアした直後に呼ぶ。`navigate_native_video_fullscreen` が pending 中に保持した
    /// 最新 nav delta を取り出して再 dispatch する。
    /// 全 pending が解消されている場合のみ drain (= 別 pending が残っているなら待つ)。
    #[cfg(windows)]
    pub(super) fn maybe_apply_deferred_native_video_nav(&mut self, ctx: &egui::Context) {
        if self.video_tile_swap_pending.is_some()
            || self.native_video_fast_swap_pending.is_some()
            || self.fs_nav_is_locked()
        {
            return;
        }
        let Some(delta) = self.native_video_deferred_nav_delta.take() else {
            return;
        };
        let Some(fs_idx) = self.fullscreen_idx else {
            return;
        };
        self.navigate_native_video_fullscreen(ctx, fs_idx, delta);
    }

    /// 動画フルスクリーンで境界 (先頭/末尾) に到達したことを示すトースト + state 更新。
    /// `navigate_native_video_fullscreen` の境界ブランチ、および Home/End キーの no-op 経路
    /// から共通で呼ぶ (動画 HUD 2 段化リデザイン Phase 1、Codex 第 1 ラウンド P2 反映)。
    #[cfg(windows)]
    pub(crate) fn show_native_video_boundary_toast(&mut self, ctx: &egui::Context, at_end: bool) {
        let hint = crate::ui_fullscreen::FsBoundaryHint::Edge {
            scope: crate::ui_fullscreen::FsBoundaryEdgeScope::Page,
            at_end,
            at: std::time::Instant::now(),
        };
        self.show_native_video_boundary_hint_overlay(hint);
        self.fs_boundary_hint = Some(hint);
        self.request_native_video_hud_repaint(ctx);
    }

    #[cfg(windows)]
    pub(super) fn adjust_native_video_tile_columns(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        delta: i32,
    ) {
        if self.video_tile_swap_pending.is_some() || self.native_video_fast_swap_pending.is_some() {
            return;
        }
        if self.fullscreen_idx != Some(fs_idx) || delta == 0 {
            return;
        }
        let candidates = crate::settings::VIDEO_TILE_COLUMN_CANDIDATES;
        let current = self.settings.video_tile_columns;
        let current_idx = candidates
            .iter()
            .position(|&cols| cols == current)
            .unwrap_or_else(|| {
                candidates
                    .iter()
                    .position(|&cols| cols >= current)
                    .unwrap_or(candidates.len().saturating_sub(1))
            });
        let next_idx = (current_idx as i32 + delta)
            .clamp(0, candidates.len().saturating_sub(1) as i32) as usize;
        let next_cols = candidates[next_idx];
        if next_cols == current {
            return;
        }
        let was_open = self.video_tile_mode_active;
        crate::logger::log(format!(
            "[video-tile] adjust_columns: fs_idx={fs_idx} delta={delta} columns {current}->{next_cols} was_open={was_open}"
        ));
        self.settings.video_tile_columns = next_cols;
        self.settings.save();
        self.video_tile_state = None;
        self.video_tile_swap_pending = None;
        if was_open {
            let screen = self.video_tile_layout_size(fs_idx, ctx);
            self.video_tile_state = self.build_video_tile_state_for(fs_idx, screen);
            self.sync_native_video_tile_overlay(ctx, fs_idx);
        }
        self.mark_native_video_hud_activity(ctx);
    }

    #[cfg(windows)]
    pub(super) fn toggle_native_video_perf_overlay(&mut self, fs_idx: usize) {
        self.video_perf_overlay_visible = !self.video_perf_overlay_visible;
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            player.set_native_perf_overlay_visible(self.video_perf_overlay_visible);
        }
    }

    #[cfg(windows)]
    pub(super) fn next_native_video_source_epoch(&mut self) -> u64 {
        let epoch = self.native_video_source_epoch_next.max(1);
        self.native_video_source_epoch_next = epoch.wrapping_add(1).max(1);
        epoch
    }

    #[cfg(windows)]
    fn start_native_video_source_swap(
        &mut self,
        ctx: &egui::Context,
        target_idx: usize,
        autoplay_override: Option<bool>,
        ignore_resume: bool,
        show_preparing_overlay: bool,
        reason: &'static str,
        history_trigger: crate::app::HistoryTrigger,
    ) -> Option<NativeVideoSourceSwapStarted> {
        let Some(from_idx) = self.fullscreen_idx else {
            return None;
        };
        if from_idx == target_idx {
            return None;
        }
        let Some(GridItem::Video(target_path)) = self.items.get(target_idx).cloned() else {
            return None;
        };
        if !matches!(self.items.get(from_idx), Some(GridItem::Video(_))) {
            return None;
        }

        self.clear_native_video_mouse_seek_holds("source_swap_fast");
        crate::logger::log(format!(
            "[native-video] fast source swap begin: reason={reason} from_idx={from_idx} -> target_idx={target_idx} target={}",
            target_path.display()
        ));
        self.save_all_video_resume_positions();
        // See the deferred-swap path above: retire the source-bound strip only after proving
        // that this player can actually yield the presenter, and while the old output is still
        // attached so its payload is cleared before ownership moves.
        let source_output_available =
            self.fs_cache
                .get(&from_idx)
                .is_some_and(|entry| match entry {
                    FsCacheEntry::Video { player, .. } => player.reusable_for_swap(),
                    _ => false,
                });
        if !source_output_available {
            return None;
        }
        self.stop_video_seek_strip_session(
            crate::video::seek_strip::SeekStripCloseCause::VideoChanged,
        );
        let native_output = match self.fs_cache.get_mut(&from_idx) {
            Some(FsCacheEntry::Video { player, .. }) => {
                player.pause_audio_output();
                player.set_playing_with_origin(false, crate::video::PlaybackStartOrigin::UserPlay);
                player.clear_audio_output_buffer();
                player.take_native_output()
            }
            _ => None,
        };
        let Some(native_output) = native_output else {
            return None;
        };

        // 旧 player を **新 VideoPlayer / 新 video-decode thread を作る前に** drop する
        // (2026-05-13 fix)。VideoPlayer::drop は `cancel` フラグを Release で立てるだけで
        // join しない (= FFmpeg 内停止中の旧 thread は cancel を観測できずに残り続ける)
        // が、`cancel` をできるだけ早く立てておくと、(1) 旧 thread が安全点に居れば
        // 早めに自発 exit する、(2) live decoder count の throttle (= 新 swap 抑制)
        // が新 video decode thread の spawn 前にもう 1 つ古い枠を空けやすくなる、という
        // 2 つの効果がある。旧コードはここで drop せず末尾の `fs_cache.remove(&from_idx)`
        // まで遅延していたため、新 video decode thread と旧 thread の生存期間が
        // build_video_player_for_open + attach + switch_native_source 全工程分だけ
        // 不必要に重なっていた。
        if from_idx != target_idx {
            self.cleanup_normalize_state_for_fs_idx(from_idx);
            self.fs_cache.remove(&from_idx);
        }

        let source_epoch = self.next_native_video_source_epoch();
        let started_at = std::time::Instant::now();
        // build_video_player_for_open 内で decoder::spawn が走るので、
        // demux thread の avformat_open_input より前に bump する必要がある
        // (Codex P2 第 16 ラウンド指摘)。
        self.activity_gate.bump();
        let mut new_player = self.build_video_player_for_open(
            target_idx,
            target_path.clone(),
            false,
            autoplay_override,
            ignore_resume,
            crate::video::VideoOutputConsumer::Presentation,
            None,
        );
        if matches!(history_trigger, crate::app::HistoryTrigger::AutoAdvance) {
            new_player
                .register_playback_start(crate::video::PlaybackStartOrigin::ContinuousAdvance);
        }
        new_player.attach_native_output(native_output);
        self.video_zoom_state = None;
        new_player.set_native_video_zoom_state(None);
        let payload = new_player.build_switch_source_payload(
            source_epoch,
            show_preparing_overlay,
            self.video_user_rotation_for_path(&target_path),
        );
        new_player.switch_native_source(payload);

        self.fs_cache.insert(
            target_idx,
            FsCacheEntry::Video {
                player: Box::new(new_player),
                load_seq: self.input_seq,
            },
        );

        // T36 (Codex R-VNORM-001): 通常 open 経路は `app.rs::open_fullscreen → ...` が
        // `init_normalize_state_for_opened_video(target_idx)` を呼ぶが、fast-swap で
        // `fs_cache` に直接 insert した場合 `open_fullscreen` 内の cache-hit 分岐で
        // この初期化がスキップされ、ノーマライズ DB lookup + UI 状態セットが走らない。
        // player の表は open 時から Pending。ここでは UI 状態と抑止状態を同期し、
        // VideoInfo が届いていれば stream 別 lookup を起動する。
        self.init_normalize_state_for_opened_video(target_idx);

        self.open_fullscreen(target_idx, history_trigger);
        self.maybe_start_normalize_scan_for_play_intent(target_idx);
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&target_idx) {
            crate::logger::log(format!(
                "[video-debug] post-swap state: idx={target_idx} engine_state={} seek_serial={} clock_is_playing={} pos={:.3} video_rx_len={} audio_rx_len={} pending_frames={}",
                player.engine_state_name(),
                player.current_seek_serial(),
                player.is_playing(),
                player.position(),
                player.video_rx_len(),
                player.audio_rx_len(),
                player.pending_frames()
            ));
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "native_presenter",
                    "post_swap_state",
                    None,
                    0,
                    &[
                        ("idx", serde_json::Value::from(target_idx as i64)),
                        (
                            "engine_state",
                            serde_json::Value::from(player.engine_state_name()),
                        ),
                        (
                            "seek_serial",
                            serde_json::Value::from(player.current_seek_serial() as i64),
                        ),
                        ("playing", serde_json::Value::from(player.is_playing())),
                        ("position", serde_json::Value::from(player.position())),
                        (
                            "video_rx_len",
                            serde_json::Value::from(player.video_rx_len() as i64),
                        ),
                        (
                            "audio_rx_len",
                            serde_json::Value::from(player.audio_rx_len() as i64),
                        ),
                        (
                            "pending_frames",
                            serde_json::Value::from(player.pending_frames() as i64),
                        ),
                    ],
                );
            }
        }
        if show_preparing_overlay {
            self.set_native_video_tile_preparing_overlay(target_idx);
        } else if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&target_idx) {
            player.set_native_tile_overlay(None);
        }
        self.sync_native_video_metadata(target_idx);
        self.sync_native_video_timeline_markers(target_idx);
        self.sync_native_video_vst3_available(target_idx);
        self.sync_native_video_vst3_panel(target_idx);

        // (旧 fs_cache.remove(&from_idx) はこの commit で take_native_output 直後に
        // 移動。詳細は上のコメント参照。)
        crate::logger::log(format!(
            "[native-video] fast source swap queued: reason={reason} from={from_idx} to={target_idx} epoch={source_epoch}"
        ));
        ctx.request_repaint();
        Some(NativeVideoSourceSwapStarted {
            from_idx,
            target_idx,
            target_path,
            source_epoch,
            started_at,
        })
    }

    #[cfg(windows)]
    pub(crate) fn try_start_video_tile_fast_swap(
        &mut self,
        ctx: &egui::Context,
        target_idx: usize,
    ) -> bool {
        // tile fast-swap も regular fast-swap と同じ video decode thread を spawn する
        // ため、`try_start_native_video_fast_swap` と同じ live count 上限で抑制する。
        // ただし throttle は「これは tile fast-swap の候補」と確定したあとに見る
        // (Codex P1 反映 — tile モード外や画像 target で誤発火しないように)。
        let Some(from_idx) = self.fullscreen_idx else {
            return false;
        };
        if from_idx == target_idx {
            return true;
        }
        if !self.video_tile_mode_active && self.video_tile_swap_pending.is_none() {
            return false;
        }
        if self.native_video_source_swap_pending.is_some() {
            return self.defer_native_video_source_swap_until_decoder_free(
                ctx,
                target_idx,
                Some(false),
                false,
                true,
                "tile",
                crate::app::HistoryTrigger::UserChosen,
            );
        }
        if self.video_tile_swap_pending.is_some() || self.native_video_fast_swap_pending.is_some() {
            return true;
        }
        // tile fast-swap は target/from が動画前提だが、念のため明示チェック。
        // `start_native_video_source_swap` 内でも同じチェックがあるが、ここで先に判定
        // しないと下の throttle が誤発火する。
        if !matches!(self.items.get(target_idx), Some(GridItem::Video(_)))
            || !matches!(self.items.get(from_idx), Some(GridItem::Video(_)))
        {
            return false;
        }

        // throttle 上限。詳細は `try_start_native_video_fast_swap` 側のコメント参照。
        let live_decoders = crate::video::decoder::LIVE_VIDEO_DECODE_THREADS
            .load(std::sync::atomic::Ordering::Acquire);
        let max_live_video_decode_threads = crate::video::decoder::MAX_LIVE_VIDEO_DECODE_THREADS;
        if live_decoders >= max_live_video_decode_threads {
            crate::logger::log(format!(
                "[native-video] fast tile swap throttled: live_video_decode_threads={live_decoders} max={max_live_video_decode_threads} target_idx={target_idx}"
            ));
            return self.defer_native_video_source_swap_until_decoder_free(
                ctx,
                target_idx,
                Some(false),
                false,
                true,
                "tile",
                crate::app::HistoryTrigger::UserChosen,
            );
        }

        let Some(started) = self.start_native_video_source_swap(
            ctx,
            target_idx,
            Some(false),
            false,
            true,
            "tile",
            crate::app::HistoryTrigger::UserChosen,
        ) else {
            return false;
        };

        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&target_idx) {
            player.set_playing_with_origin(false, crate::video::PlaybackStartOrigin::UserPlay);
        }
        self.video_tile_mode_active = true;
        self.video_tile_swap_pending = Some(VideoTileSwapPending {
            target_idx: started.target_idx,
            target_path: started.target_path,
            source_epoch: started.source_epoch,
            started_at: started.started_at,
            deadline: started.started_at + std::time::Duration::from_secs(2),
            parked_live_window_id: self.native_video_parked_live_input_window_id,
        });
        self.video_tile_reopen_pending = false;
        self.video_tile_reopen_deadline = None;
        crate::logger::log(format!(
            "[native-video] fast tile swap: from={} to={} epoch={}",
            started.from_idx, started.target_idx, started.source_epoch
        ));
        true
    }

    #[cfg(windows)]
    pub(crate) fn try_start_native_video_fast_swap(
        &mut self,
        ctx: &egui::Context,
        target_idx: usize,
        autoplay_override: Option<bool>,
        ignore_resume: bool,
        history_trigger: crate::app::HistoryTrigger,
    ) -> bool {
        // Gate checks first: 「これは本当に video→video fast-swap の候補か」が確定する
        // までは throttle 判定もしない。`live_count >= MAX` のときに throttle が早く
        // 走ると、動画→画像のような fast-swap 対象外の navigation まで握り潰してしまう
        // (Codex P1 反映)。
        if self.native_video_source_swap_pending.is_some() {
            return self.defer_native_video_source_swap_until_decoder_free(
                ctx,
                target_idx,
                autoplay_override,
                ignore_resume,
                false,
                "navigation",
                history_trigger,
            );
        }
        if self.native_video_fast_swap_pending.is_some() || self.video_tile_swap_pending.is_some() {
            return true;
        }
        if self.video_tile_mode_active {
            return false;
        }
        self.cancel_stale_video_tile_reopen(self.fullscreen_idx, "native-fast-swap");
        let Some(from_idx) = self.fullscreen_idx else {
            return false;
        };
        if from_idx == target_idx {
            return true;
        }
        // 動画→動画 fast-swap でないなら通常 open 経路に流す。`start_native_video_source_swap`
        // 内でも同じチェックがあるが、ここで先に判定しないと下の throttle が誤発火する。
        if !matches!(self.items.get(target_idx), Some(GridItem::Video(_)))
            || !matches!(self.items.get(from_idx), Some(GridItem::Video(_)))
        {
            return false;
        }

        // fast-swap 連射で HW decoder context (D3D11VA surface pool / video processor
        // slot) が短時間に重なり、新 video decode thread の `avcodec_send_packet` が
        // driver 内で永続待機する事象がある (2026-05-13 ログ調査)。`VideoPlayer::drop`
        // が cancel フラグを立てても、FFmpeg 内停止中の旧 thread は cancel を観測できず
        // 居座るので、`LIVE_VIDEO_DECODE_THREADS` が上限を超えていれば新 swap を抑制する。
        //
        // 上限は「現在再生中の 1 個」も含めた **総 live 数** でカウントしている。
        // 2026-05-15 の実機ログで、旧 decoder と新 decoder が重なっただけでも
        // D3D11VA / shared texture / keyed mutex 経路が秒単位に詰まり、最終的に
        // DXGI device removed へ進むことを確認した。mIV の fast-swap は decoder
        // create/drop と shared-output 回収が密に重なるため、安定性優先で
        // `MAX_LIVE_VIDEO_DECODE_THREADS=1` (= `>= 1` で抑制) とし、旧 decoder の
        // exit を待ってから次の HW decode を開始する。
        // UI thread をブロックする待ち合わせは禁止 (Codex 指摘 #1、2026-05-15)。
        // `>= MAX` のときは旧 player から NativeVideoOutput だけを退避し、
        // presenter HWND / DComp tree を表示したまま `NativeVideoSourceSwapPending` で
        // live=0 を待つ。normal open へ fallback すると旧 presenter が先に閉じ、
        // 新 presenter が出るまで背後のアプリや黒画面が 150-300ms 見えるため。
        // これにより「同時 HW decoder は 1 本」のまま、fullscreen を消さずに最新
        // target へ進められる。
        let live_decoders = crate::video::decoder::LIVE_VIDEO_DECODE_THREADS
            .load(std::sync::atomic::Ordering::Acquire);
        let max_live_video_decode_threads = crate::video::decoder::MAX_LIVE_VIDEO_DECODE_THREADS;
        if live_decoders >= max_live_video_decode_threads {
            crate::logger::log(format!(
                "[native-video] fast video swap throttled: live_video_decode_threads={live_decoders} max={max_live_video_decode_threads} target_idx={target_idx}"
            ));
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "native_video",
                    "fast_swap_throttled",
                    None,
                    0,
                    &[
                        (
                            "live_video_decode_threads",
                            serde_json::Value::from(live_decoders as i64),
                        ),
                        (
                            "max",
                            serde_json::Value::from(max_live_video_decode_threads as i64),
                        ),
                        ("target_idx", serde_json::Value::from(target_idx as i64)),
                    ],
                );
            }
            return self.defer_native_video_source_swap_until_decoder_free(
                ctx,
                target_idx,
                autoplay_override,
                ignore_resume,
                false,
                "navigation",
                history_trigger,
            );
        }

        // Even when the decoder slot is free, do not create/drop a decoder for every
        // intermediate wheel target. Rapid navigation can still create hundreds of
        // D3D11VA decoders and shared-output textures per minute with only one live
        // decoder at a time, which is enough to hit driver/resource pressure. Keep
        // the existing native presenter visible and coalesce wheel movement; the
        // pending target is updated by `defer_native_video_source_swap_until_decoder_free`.
        self.defer_native_video_source_swap_until_decoder_free(
            ctx,
            target_idx,
            autoplay_override,
            ignore_resume,
            false,
            "navigation",
            history_trigger,
        )
    }

    #[cfg(windows)]
    pub(super) fn open_native_video_fullscreen_from_navigation(
        &mut self,
        ctx: &egui::Context,
        idx: usize,
        history_trigger: crate::app::HistoryTrigger,
    ) {
        self.open_native_video_fullscreen_from_navigation_with_options(
            ctx,
            idx,
            None,
            false,
            history_trigger,
        );
    }

    #[cfg(windows)]
    pub(super) fn open_native_video_fullscreen_from_navigation_with_options(
        &mut self,
        ctx: &egui::Context,
        idx: usize,
        autoplay_override: Option<bool>,
        ignore_resume: bool,
        history_trigger: crate::app::HistoryTrigger,
    ) {
        self.open_native_video_target(
            ctx,
            idx,
            autoplay_override,
            ignore_resume,
            history_trigger,
            NativeVideoTargetAdmission::AcceptedContinuation,
        );
    }

    /// Home/End and HUD targeting enter through the same input admission. Async
    /// results and EOF have already been accepted and retain the continuation API.
    #[cfg(windows)]
    fn open_native_video_fullscreen_from_input(
        &mut self,
        ctx: &egui::Context,
        idx: usize,
        history_trigger: crate::app::HistoryTrigger,
    ) {
        self.open_native_video_target(
            ctx,
            idx,
            None,
            false,
            history_trigger,
            NativeVideoTargetAdmission::NewInput,
        );
    }

    #[cfg(windows)]
    fn native_video_target_admission_allowed(&self, admission: NativeVideoTargetAdmission) -> bool {
        match admission {
            NativeVideoTargetAdmission::AcceptedContinuation => true,
            NativeVideoTargetAdmission::NewInput => {
                !self.fs_nav_is_locked() && !self.fs_navigation_sequence_blocks_new_target()
            }
        }
    }

    #[cfg(windows)]
    fn open_native_video_target(
        &mut self,
        ctx: &egui::Context,
        idx: usize,
        autoplay_override: Option<bool>,
        ignore_resume: bool,
        history_trigger: crate::app::HistoryTrigger,
        admission: NativeVideoTargetAdmission,
    ) {
        if !self.native_video_target_admission_allowed(admission) {
            return;
        }
        self.sync_main_selection_from_viewer_idx(idx);

        // 7e: VST ホスト表示中に native ナビ (native HUD の前後ファイル / NavigateItem / wheel) で別
        // 動画へ移るとき、下の fast-swap が presenter を再利用 / `take_native_output` で破棄する前に
        // VST ホストを畳む。さもないと VST editor / topmost / owner が dying/再利用 presenter に残る
        // (Codex P1)。**ただし exit_video_audio_vst は presenter を re-hide してしまう** — この native
        // 経路は直後に**通常動画**の fast-swap が同 presenter を再利用して次動画を**映像表示**するので、
        // re-hide すると次動画が hidden presenter で開いて真っ黒になる (Codex P1 v2)。よって GUI/owner
        // だけ畳んで presenter は**可視のまま**にし、音声モードも抜ける (open_fullscreen 完了時にも
        // None 化されるが、swap 中フレームで音楽ビュー扱いにならないよう先に落とす)。
        if let Some(cur) = self.fullscreen_idx
            && self.video_audio_vst_active_for(cur)
        {
            self.teardown_video_audio_vst_gui();
            self.video_audio_vst = None;
            self.video_audio_mode = None;
            self.video_audio_mode_runtime = None;
            crate::logger::log(format!(
                "[video-audio-vst] left VST host for native video nav (presenter kept visible) fs_idx={cur}"
            ));
        }

        // fast-swap / tile-swap は presenter を再利用し、確定は deferred source-swap 完了時の
        // open_fullscreen で行う。presentation 維持 (「別ウィンドウで開く」設定を手動ナビで再適用
        // しない) は、その完了時 open_fullscreen 冒頭の一括ガードが現在の viewer_presentation から
        // 焼き付けるので、ここでは live one-shot を clear して、この関数がすぐ return した後に
        // auto-advance の明示 one-shot 等が別 open へ漏れるのを防ぐだけにする。
        if self.try_start_video_tile_fast_swap(ctx, idx) {
            self.fs_media_open_forced_presentation = None;
            return;
        }
        if self.try_start_native_video_fast_swap(
            ctx,
            idx,
            autoplay_override,
            ignore_resume,
            history_trigger,
        ) {
            self.fs_media_open_forced_presentation = None;
            return;
        }
        let started = std::time::Instant::now();
        let from_idx = self.fullscreen_idx;
        let restore_video_tile = self.video_tile_mode_active;
        let restore_target_is_video = matches!(self.items.get(idx), Some(GridItem::Video(_)));
        crate::logger::log(format!(
            "[native-video] wheel navigation open: from={from_idx:?} to={idx} tile_restore={restore_video_tile} target_video={restore_target_is_video}"
        ));
        if restore_video_tile {
            self.video_tile_state = None;
            self.video_tile_swap_pending = None;
            if let Some(current_idx) = self.fullscreen_idx {
                self.set_native_video_tile_preparing_overlay(current_idx);
            }
            if restore_target_is_video {
                self.video_tile_mode_active = true;
                self.video_tile_reopen_pending = true;
                self.video_tile_reopen_deadline =
                    Some(std::time::Instant::now() + std::time::Duration::from_secs(3));
            } else {
                self.video_tile_mode_active = false;
                self.video_tile_reopen_pending = false;
                self.video_tile_reopen_deadline = None;
            }
        } else {
            self.cancel_stale_video_tile_reopen(from_idx, "wheel-open");
        }

        if self.native_video_parked_live_input_window_id.is_some() && self.viewer_item_is_media(idx)
        {
            self.open_parked_live_media_from_navigation(
                ctx,
                idx,
                history_trigger,
                autoplay_override,
                ignore_resume,
            );
            return;
        }
        self.fs_video_open_autoplay_override = autoplay_override;
        self.fs_video_open_ignore_resume_once = ignore_resume;
        let cursor_state = self.fullscreen_cursor_state();
        self.open_fullscreen(idx, history_trigger);
        self.restore_fullscreen_cursor_state(ctx, cursor_state);

        if restore_video_tile && restore_target_is_video {
            self.set_native_video_tile_preparing_overlay(idx);
        } else if restore_video_tile {
            self.video_tile_mode_active = false;
            self.video_tile_reopen_pending = false;
            self.video_tile_reopen_deadline = None;
        }
        crate::logger::log(format!(
            "[native-video] wheel navigation open queued: to={idx} elapsed_ms={:.1}",
            started.elapsed().as_secs_f64() * 1000.0
        ));
        ctx.request_repaint();
    }

    #[cfg(windows)]
    pub(super) fn handle_native_video_mouse_button(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        event: crate::video::native_window::NativeVideoMouseButtonEvent,
    ) -> Option<super::DetachedCloseOwner> {
        use crate::video::native_window::NativeVideoMouseButton;

        self.mark_native_video_hud_activity(ctx);
        if matches!(
            event.button,
            NativeVideoMouseButton::Extra1 | NativeVideoMouseButton::Extra2
        ) && !event.down
        {
            crate::mouse_seek_debug::log_app_mouse(event.receipt, "release_no_action");
        }
        let right_drag_owner = self
            .native_video_parked_live_input_window_id
            .map(crate::ring_shortcut::RightDragOwner::DetachedWindow)
            .unwrap_or(crate::ring_shortcut::RightDragOwner::Root);
        if event.button == NativeVideoMouseButton::Right && !event.double_click {
            let pos = egui::pos2(event.x as f32, event.y as f32);
            if !event.down && self.mouse_ring_suppress_context_menu_once {
                self.mouse_ring_suppress_context_menu_once = false;
                self.native_video_secondary_press_start = None;
                return None;
            }
            let right_drag_mode = self
                .settings
                .ring_shortcuts
                .right_drag_mode(crate::ring_shortcut::RightDragContext::VideoFullscreen);
            if self.fs_context_menu_idx.is_some() {
                // The presenter receives native input behind the egui menu. Consume both
                // press and release: letting the press through starts a ring/gesture whose
                // release is then swallowed, leaving a stuck interaction. A new right press
                // dismisses the menu only, matching the existing left-click dismissal.
                self.native_video_secondary_press_start = None;
                if event.down {
                    self.fs_context_menu_idx = None;
                    ctx.request_repaint();
                }
                return None;
            }
            if event.down {
                self.native_video_last_move_client = Some((event.x, event.y));
                match right_drag_mode {
                    crate::ring_shortcut::RightDragMode::RingShortcut => self
                        .start_mouse_ring_flick(
                            ctx,
                            right_drag_owner,
                            crate::ring_shortcut::RingShortcutContext::VideoFullscreen,
                            pos,
                            None,
                        ),
                    crate::ring_shortcut::RightDragMode::MouseGesture => self.start_mouse_gesture(
                        ctx,
                        right_drag_owner,
                        crate::ring_shortcut::RightDragContext::VideoFullscreen,
                        pos,
                        None,
                    ),
                    crate::ring_shortcut::RightDragMode::Disabled
                    | crate::ring_shortcut::RightDragMode::Unknown(_) => {
                        if right_drag_owner == crate::ring_shortcut::RightDragOwner::Root {
                            self.native_video_secondary_press_start =
                                Some((std::time::Instant::now(), pos));
                            ctx.request_repaint_after(std::time::Duration::from_millis(400));
                        } else {
                            // Disabled right-drag keeps passive right-click as a no-op.
                            self.native_video_secondary_press_start = None;
                        }
                    }
                }
                return None;
            }
            if self.mouse_ring_flick.is_some() {
                let outcome = self.update_native_mouse_ring_flick(
                    ctx,
                    right_drag_owner,
                    crate::ring_shortcut::RingShortcutContext::VideoFullscreen,
                    pos,
                    false,
                    true,
                );

                debug_assert!(outcome.close_results.detached.len() <= 1);
                if let Some(owner) = outcome.close_results.detached.into_iter().next() {
                    return Some(owner);
                }
                let outcome = outcome.outcome;
                if matches!(
                    outcome,
                    crate::ring_shortcut::MouseFlickOutcome::Fired
                        | crate::ring_shortcut::MouseFlickOutcome::Cancelled
                ) {
                    return None;
                }
                if matches!(outcome, crate::ring_shortcut::MouseFlickOutcome::ShortTap) {
                    return self.handle_native_video_short_right_click(
                        ctx,
                        right_drag_owner,
                        fs_idx,
                        pos,
                    );
                }
            }
            if self.mouse_gesture.is_some() {
                let outcome = self.update_native_mouse_gesture(
                    ctx,
                    right_drag_owner,
                    crate::ring_shortcut::RightDragContext::VideoFullscreen,
                    pos,
                    false,
                    true,
                );

                debug_assert!(outcome.close_results.detached.len() <= 1);
                if let Some(owner) = outcome.close_results.detached.into_iter().next() {
                    return Some(owner);
                }
                let outcome = outcome.outcome;
                if matches!(
                    outcome,
                    crate::ring_shortcut::MouseFlickOutcome::Fired
                        | crate::ring_shortcut::MouseFlickOutcome::Cancelled
                ) {
                    return None;
                }
                if matches!(outcome, crate::ring_shortcut::MouseFlickOutcome::ShortTap) {
                    return self.handle_native_video_short_right_click(
                        ctx,
                        right_drag_owner,
                        fs_idx,
                        pos,
                    );
                }
            }
            if let Some((start_time, start_pos)) = self.native_video_secondary_press_start.take() {
                #[cfg(test)]
                let start_time = context_menu_tests::PressTimeForTest(start_time);
                if pos.distance(start_pos) < 20.0 {
                    if start_time.elapsed() >= std::time::Duration::from_millis(400) {
                        self.fs_context_menu_idx = Some(fs_idx);
                        self.fs_context_menu_pos = pos;
                        ctx.request_repaint();
                    } else {
                        return self.handle_native_video_short_right_click(
                            ctx,
                            right_drag_owner,
                            fs_idx,
                            pos,
                        );
                    }
                }
                return None;
            }
            if right_drag_owner == crate::ring_shortcut::RightDragOwner::Root {
                return self.handle_native_video_short_right_click(
                    ctx,
                    right_drag_owner,
                    fs_idx,
                    pos,
                );
            }
            return None;
        }
        if event.button == NativeVideoMouseButton::Left
            && !event.double_click
            && self.cancel_mouse_right_drag_on_primary_press(right_drag_owner, event.down)
        {
            // Native clicks become actions only when a remembered down is paired
            // with its up. Dropping the down here therefore consumes both halves.
            self.native_video_pointer_down = None;
            return None;
        }
        if let Some(forward) = native_video_extra_button_press(event) {
            self.native_video_pointer_down = None;
            let slot = if forward {
                crate::ring_shortcut::MouseButtonSlot::Forward
            } else {
                crate::ring_shortcut::MouseButtonSlot::Back
            };
            let result = self.dispatch_mouse_button(
                ctx,
                slot,
                crate::app::ActionSurface::Viewer,
                "native-video-mouse",
            );
            self.mouse_ring_nav = result.navigation.map(Box::new);
            if let Some(action) = result.dispatched_action
                && crate::app::gamepad_input::video_seek_ring_action(&action).is_some()
            {
                self.arm_native_video_mouse_seek_hold(
                    fs_idx,
                    self.fs_cache
                        .get(&fs_idx)
                        .and_then(|entry| match entry {
                            FsCacheEntry::Video { player, .. } => player.native_source_epoch(),
                            _ => None,
                        })
                        .unwrap_or(0),
                    event,
                    slot,
                    action,
                    sample_native_mouse_repeat_timing(),
                    std::time::Instant::now(),
                );
            }
            crate::mouse_seek_debug::log_app_mouse(
                event.receipt,
                if forward {
                    "press_mouse_forward_routed"
                } else {
                    "press_mouse_back_routed"
                },
            );
            debug_assert!(result.close_results.detached.len() <= 1);
            return result.close_results.detached.into_iter().next();
        }
        if event.button == NativeVideoMouseButton::Middle {
            self.native_video_pointer_down = None;
            if event.double_click {
                self.native_video_middle_press_start = None;
                return None;
            }
            if event.down {
                self.native_video_middle_press_start = Some(super::NativeVideoMiddlePressStart {
                    fs_idx,
                    x: event.x,
                    y: event.y,
                    at: std::time::Instant::now(),
                });
                return None;
            }
            let Some(start) = self.native_video_middle_press_start.take() else {
                return None;
            };
            if start.fs_idx != fs_idx {
                return None;
            }
            let dx = event.x - start.x;
            let dy = event.y - start.y;
            let moved_sq = dx.saturating_mul(dx) + dy.saturating_mul(dy);
            let threshold = crate::ui_fullscreen::MIDDLE_DRAG_THRESHOLD_PX.ceil() as i32;
            let click_like = moved_sq <= threshold.saturating_mul(threshold)
                && start.at.elapsed() <= std::time::Duration::from_millis(500);
            if click_like {
                let result = self.dispatch_mouse_button(
                    ctx,
                    crate::ring_shortcut::MouseButtonSlot::Middle,
                    crate::app::ActionSurface::Viewer,
                    "native-video-middle-mouse",
                );
                self.mouse_ring_nav = result.navigation.map(Box::new);
                ctx.request_repaint();
                debug_assert!(result.close_results.detached.len() <= 1);
                return result.close_results.detached.into_iter().next();
            }
            return None;
        }
        if event.button != NativeVideoMouseButton::Left {
            return None;
        }

        if self.fs_context_menu_idx.is_some() {
            // egui fallback menu の外側を動画上でクリックした場合。その click は menu を
            // 閉じるためだけの入力であり、背面 presenter の再生トグルへ渡さない。
            self.native_video_pointer_down = None;
            self.native_video_context_menu_dismiss_click_started_at = None;
            if event.down {
                self.fs_context_menu_idx = None;
                ctx.request_repaint();
            }
            return None;
        }

        if let Some(started_at) = self.native_video_context_menu_dismiss_click_started_at {
            // Win32 TrackPopupMenuEx を閉じたクリックは presenter の queue に遅れて届く。
            // 500ms は click sequence の相関上限で、時間経過による挙動変更ではない。
            if started_at.elapsed() <= std::time::Duration::from_millis(500) {
                self.native_video_pointer_down = None;
                if !event.down {
                    self.native_video_context_menu_dismiss_click_started_at = None;
                }
                return None;
            }
            self.native_video_context_menu_dismiss_click_started_at = None;
        }

        if event.double_click {
            self.native_video_pointer_down = None;
            return None;
        }

        let panorama_drag_in_progress = matches!(
            self.native_video_pointer_down,
            Some(NativeVideoPointerDown::PanoramaDrag { fs_idx: drag_idx, .. })
                if drag_idx == fs_idx
        );
        if self.native_video_panorama_input_active(fs_idx) || panorama_drag_in_progress {
            if event.down {
                if let Some((size, pixels_per_point)) =
                    self.native_video_overlay_geometry_points(fs_idx)
                {
                    self.native_video_pointer_down = Some(NativeVideoPointerDown::PanoramaDrag {
                        fs_idx,
                        last_position_points: egui::pos2(
                            event.x as f32 / pixels_per_point,
                            event.y as f32 / pixels_per_point,
                        ),
                        viewport_height_points: size.y,
                        pixels_per_point,
                    });
                } else {
                    self.native_video_pointer_down = None;
                }
            } else {
                self.native_video_pointer_down = None;
            }
            return None;
        }

        let zoom_pan_in_progress = matches!(
            self.native_video_pointer_down,
            Some(NativeVideoPointerDown::ZoomPan { fs_idx: drag_idx, .. })
                if drag_idx == fs_idx
        );
        if self.native_video_zoom_input_active(fs_idx) || zoom_pan_in_progress {
            if event.down {
                if let (Some((_, pixels_per_point)), Some(region)) = (
                    self.native_video_overlay_geometry_points(fs_idx),
                    self.native_video_zoom_input_region(fs_idx),
                ) {
                    self.native_video_pointer_down = Some(NativeVideoPointerDown::ZoomPan {
                        fs_idx,
                        last_position_points: egui::pos2(
                            event.x as f32 / pixels_per_point,
                            event.y as f32 / pixels_per_point,
                        ),
                        region_size_points: egui::vec2(
                            region.size_points[0],
                            region.size_points[1],
                        ),
                        pixels_per_point,
                    });
                } else {
                    self.native_video_pointer_down = None;
                }
            } else {
                self.native_video_pointer_down = None;
            }
            return None;
        }

        if event.down {
            self.native_video_pointer_down = Some(NativeVideoPointerDown::PlaybackClick {
                fs_idx,
                x: event.x,
                y: event.y,
                at: std::time::Instant::now(),
            });
            return None;
        }

        let Some(NativeVideoPointerDown::PlaybackClick {
            fs_idx: start_fs_idx,
            x: start_x,
            y: start_y,
            at: started_at,
        }) = self.native_video_pointer_down.take()
        else {
            return None;
        };
        if start_fs_idx != fs_idx {
            return None;
        }
        let dx = event.x - start_x;
        let dy = event.y - start_y;
        let moved_sq = dx.saturating_mul(dx) + dy.saturating_mul(dy);
        #[cfg(test)]
        let started_at = context_menu_tests::PressTimeForTest(started_at);
        let click_like =
            moved_sq <= 36 && started_at.elapsed() <= std::time::Duration::from_millis(500);
        if !click_like || self.dsp_bridge.has_visible_editor() {
            return None;
        }
        self.handle_native_video_toggle_play_command(ctx, fs_idx);
        None
    }

    #[cfg(windows)]
    fn handle_native_video_short_right_click(
        &mut self,
        ctx: &egui::Context,
        owner: crate::ring_shortcut::RightDragOwner,
        fs_idx: usize,
        pos: egui::Pos2,
    ) -> Option<super::DetachedCloseOwner> {
        if let crate::ring_shortcut::RightDragOwner::DetachedWindow(window_id) = owner {
            self.queue_recognized_detached_right_drag_command(
                window_id,
                crate::ring_shortcut::RightDragCommand::ViewerShortRightClick {
                    context: crate::ring_shortcut::RightDragContext::VideoFullscreen,
                    pos,
                },
                "passive_right_drag_short_tap",
            );
            ctx.request_repaint();
            return None;
        }
        if self.apply_viewer_short_right_click_action(
            crate::ring_shortcut::RightDragContext::VideoFullscreen,
            Some(fs_idx),
            pos,
        ) {
            let result = self.handle_fullscreen_close_request_immediate();
            ctx.request_repaint();
            return result.detached_close_owner;
        }
        ctx.request_repaint();
        None
    }

    #[cfg(windows)]
    pub(crate) fn maybe_open_native_video_secondary_long_press_menu(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
    ) {
        if self
            .settings
            .ring_shortcuts
            .mouse_ring_enabled(crate::ring_shortcut::RingShortcutContext::VideoFullscreen)
            || self.fs_context_menu_idx.is_some()
        {
            return;
        }
        let Some((start_time, pos)) = self.native_video_secondary_press_start else {
            return;
        };
        let current_pos = self
            .native_video_last_move_client
            .map(|(x, y)| egui::pos2(x as f32, y as f32))
            .unwrap_or(pos);
        if current_pos.distance(pos) >= 20.0 {
            return;
        }
        #[cfg(test)]
        let start_time = context_menu_tests::PressTimeForTest(start_time);
        let remaining = std::time::Duration::from_millis(400).saturating_sub(start_time.elapsed());
        if remaining.is_zero() {
            self.native_video_secondary_press_start = None;
            self.fs_context_menu_idx = Some(fs_idx);
            self.fs_context_menu_pos = pos;
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(remaining);
        }
    }

    #[cfg(windows)]
    pub(crate) fn mark_native_video_hud_activity(&mut self, ctx: &egui::Context) {
        let now = std::time::Instant::now();
        // ネイティブビデオウィンドウの pointer 入力は eframe フルスクリーンビューポートの
        // input には現れないため、カーソル auto-hide のアクティビティタイマもここで更新する。
        // キー操作はカーソルを再表示しないので `request_native_video_hud_repaint` を使う。
        self.cursor_last_activity = Some(now);
        if matches!(
            self.cursor_hide_reason,
            Some(crate::ui_fullscreen::FsCursorHide::Idle)
        ) {
            self.cursor_hide_reason = None;
        }
        // eframe 経由の pointer 活動は native presenter HWND の `push_native_event` を
        // 経由しないことがあるため、current の player に明示的に伝搬する。
        if let Some(idx) = self.fullscreen_idx
            && let Some(crate::fs_animation::FsCacheEntry::Video { player, .. }) =
                self.fs_cache.get(&idx)
        {
            player.mark_cursor_activity();
        }
        ctx.request_repaint();
    }

    #[cfg(windows)]
    pub(crate) fn request_native_video_hud_repaint(&mut self, ctx: &egui::Context) {
        if let Some(idx) = self.fullscreen_idx
            && let Some(crate::fs_animation::FsCacheEntry::Video { player, .. }) =
                self.fs_cache.get(&idx)
        {
            player.request_native_overlay_render();
        }
        ctx.request_repaint();
    }
}

#[cfg(all(test, windows))]
mod deinterlace_routing_tests {
    use super::App;
    use crate::settings::VideoDeinterlaceMode;
    use crate::video::NativeVideoOutputEvent;

    #[test]
    fn deinterlace_is_video_only_while_audio_track_selection_remains_allowed() {
        assert!(!App::native_event_allowed_in_music_shell(
            &NativeVideoOutputEvent::SetDeinterlaceMode {
                mode: VideoDeinterlaceMode::On
            }
        ));
        assert!(App::native_event_allowed_in_music_shell(
            &NativeVideoOutputEvent::SelectAudioTrack { stream_index: 1 }
        ));
    }
}

#[cfg(all(test, windows))]
mod manual_nav_wrap_native_media_tests {
    use super::*;
    use crate::ui_fullscreen::page_turn_submission_tests::ready_app;

    #[test]
    fn boundary_advance_1023_video_next_file_reports_boundary_advance_as_accepted() {
        for advance in [false, true] {
            let ctx = egui::Context::default();
            let mut app = ready_app(&ctx, crate::settings::SpreadMode::Ltr);
            app.items = (0..4)
                .map(|idx| GridItem::Video(app.tmp.path().join(format!("video-{idx}.mp4"))))
                .collect();
            app.current_folder = Some(app.tmp.path().to_path_buf());
            app.settings.fullscreen_manual_nav_advance_folder = advance;
            app.fullscreen_idx = Some(3);
            assert!(matches!(
                app.spread_page_nav(1),
                crate::ui_fullscreen::FsPageNav::Boundary { at_end: true }
            ));
            let result = app.execute_video_key_action(
                &ctx,
                3,
                KeyAction::VideoNextFile,
                VideoKeyActionSurface::Native,
            );
            if advance {
                assert!(matches!(result, VideoKeyActionResult::Accepted(_)));
                let pending = app
                    .folder_nav_pending
                    .as_ref()
                    .expect("fullscreen DFS started");
                assert!(pending.forward);
                assert!(matches!(&pending.mode, FolderNavMode::Fullscreen));
                assert!(app.fs_boundary_hint.is_none());
                assert!(matches!(
                    app.execute_video_key_action(
                        &ctx,
                        3,
                        KeyAction::VideoNextFile,
                        VideoKeyActionSurface::Native,
                    ),
                    VideoKeyActionResult::Rejected
                ));
                assert_eq!(app.pending_folder_nav_steps, 0);
                app.cancel_pending_folder_nav();
            } else {
                assert!(matches!(result, VideoKeyActionResult::Rejected));
                assert!(app.folder_nav_pending.is_none());
                assert!(matches!(
                    app.fs_boundary_hint,
                    Some(crate::ui_fullscreen::FsBoundaryHint::Edge { at_end: true, .. })
                ));
            }
            assert!(app.media_navigation_pending.is_none());
        }
    }

    #[test]
    fn boundary_advance_1023_native_boundary_routes_once_and_keeps_previous_at_edge() {
        for (advance, delta) in [(true, 1), (true, -1), (false, 1)] {
            let ctx = egui::Context::default();
            let mut app = ready_app(&ctx, crate::settings::SpreadMode::Ltr);
            app.items = (0..4)
                .map(|idx| GridItem::Video(app.tmp.path().join(format!("video-{idx}.mp4"))))
                .collect();
            app.current_folder = Some(app.tmp.path().to_path_buf());
            app.settings.fullscreen_manual_nav_advance_folder = advance;
            let current = if delta > 0 { 3 } else { 0 };
            app.fullscreen_idx = Some(current);
            assert!(matches!(
                app.spread_page_nav(delta),
                crate::ui_fullscreen::FsPageNav::Boundary { .. }
            ));
            app.navigate_native_video_fullscreen(&ctx, current, delta);
            if advance && delta > 0 {
                assert!(app.folder_nav_pending.is_some());
                assert!(app.fs_boundary_hint.is_none());
                for _ in 0..5 {
                    app.navigate_native_video_fullscreen(&ctx, current, delta);
                }
                assert_eq!(app.pending_folder_nav_steps, 0);
                assert!(app.native_video_deferred_nav_delta.is_none());
                app.cancel_pending_folder_nav();
            } else {
                assert!(app.folder_nav_pending.is_none());
                assert!(matches!(
                    app.fs_boundary_hint,
                    Some(crate::ui_fullscreen::FsBoundaryHint::Edge { at_end, .. })
                        if at_end == (delta > 0)
                ));
            }
            assert!(app.media_navigation_pending.is_none());
        }
    }

    #[test]
    fn boundary_advance_1023_media_completion_takes_pending_before_both_landings_advance() {
        for landing in [
            ManualMediaNavigationLanding::Fullscreen,
            ManualMediaNavigationLanding::NativeVideo,
        ] {
            let ctx = egui::Context::default();
            let mut app = crate::app::setup_app_for_test();
            app.items = vec![GridItem::Video(app.tmp.path().join("last.mp4"))];
            app.visible_indices = vec![0];
            app.fullscreen_idx = Some(0);
            app.current_folder = Some(app.tmp.path().to_path_buf());
            app.settings.fullscreen_manual_nav_advance_folder = true;
            let (request_tx, _request_rx) = std::sync::mpsc::channel();
            let (result_tx, result_rx) = std::sync::mpsc::channel();
            app.media_navigation_resolver = Some(MediaNavigationResolver {
                request_tx,
                result_rx,
                next_request_id: 2,
            });
            app.media_navigation_pending = Some(MediaNavigationPending {
                request_id: 1,
                items_generation: app.items_generation,
                input_seq: app.input_seq,
                owner_window_id: app.current_media_navigation_owner(),
                fullscreen_idx: Some(0),
                source: "boundary_advance_1023",
                action: MediaNavigationAction::Manual {
                    fs_idx: 0,
                    delta: 1,
                    landing,
                },
                started_at: std::time::Instant::now(),
            });
            result_tx
                .send(MediaNavigationResolverResponse {
                    request_id: 1,
                    result: MediaNavigationResolveResult {
                        target_idx: None,
                        missing: vec![],
                    },
                })
                .unwrap();
            app.poll_media_navigation_pending(&ctx);
            assert!(app.media_navigation_pending.is_none());
            assert!(app.folder_nav_pending.is_some());
            assert!(app.fs_boundary_hint.is_none());
            assert_eq!(app.pending_folder_nav_steps, 0);
            app.poll_media_navigation_pending(&ctx);
            assert_eq!(app.pending_folder_nav_steps, 0);
            app.cancel_pending_folder_nav();
        }
    }

    #[test]
    fn boundary_advance_1023_native_input_during_folder_move_starts_no_media_request() {
        let ctx = egui::Context::default();
        let mut app = ready_app(&ctx, crate::settings::SpreadMode::Single);
        app.items = (0..4)
            .map(|idx| GridItem::Video(app.tmp.path().join(format!("video-{idx}.mp4"))))
            .collect();
        app.settings.fullscreen_manual_nav_advance_folder = true;
        app.fullscreen_idx = Some(0);
        let (_sender, receiver) = std::sync::mpsc::channel();
        app.folder_nav_pending = Some(FolderNavPending {
            cancel: Arc::new(AtomicBool::new(false)),
            rx: receiver,
            forward: true,
            mode: FolderNavMode::Fullscreen,
        });
        assert!(app.native_video_target_admission_allowed(NativeVideoTargetAdmission::NewInput));
        assert!(!app.try_navigate_native_video_fullscreen(&ctx, 0, 1));
        assert!(app.media_navigation_resolver.is_none());
        assert!(app.media_navigation_pending.is_none());
        assert!(app.native_video_deferred_nav_delta.is_none());
        assert!(app.fs_boundary_hint.is_none());
        assert!(app.folder_nav_pending.is_some());
        assert_eq!(app.pending_folder_nav_steps, 0);
        app.cancel_pending_folder_nav();
    }

    #[test]
    fn manual_nav_wrap_native_media_wrap_uses_input_direction_and_one_required_match() {
        for forward in [false, true] {
            let ctx = egui::Context::default();
            let mut app = ready_app(&ctx, crate::settings::SpreadMode::Ltr);
            app.items = (0..4)
                .map(|idx| GridItem::Video(app.tmp.path().join(format!("video-{idx}.mp4"))))
                .collect();
            app.settings.fullscreen_manual_nav_wrap = true;
            let current = if forward { 3 } else { 0 };
            app.fullscreen_idx = Some(current);
            let delta = if forward { 3 } else { -3 };
            assert!(
                matches!(app.spread_page_nav(delta), crate::ui_fullscreen::FsPageNav::Wrap(target) if target.forward == forward)
            );
            let (candidates, count, source) = app.capture_manual_media_request_for_test(|app| {
                app.navigate_native_video_fullscreen(&ctx, current, delta);
            });
            assert_eq!(
                candidates,
                if forward {
                    vec![0, 1, 2]
                } else {
                    vec![3, 2, 1]
                }
            );
            assert_eq!(
                count, 1,
                "Wrap is one input-directed step, not the numeric distance across the list"
            );
            assert_eq!(source, "native_media_window_manual");
        }
    }

    #[test]
    fn manual_nav_wrap_native_media_delta_uses_the_setting() {
        for wrap in [false, true] {
            for forward in [false, true] {
                let ctx = egui::Context::default();
                let mut app = ready_app(&ctx, crate::settings::SpreadMode::Single);
                app.items = (0..4)
                    .map(|idx| GridItem::Video(app.tmp.path().join(format!("video-{idx}.mp4"))))
                    .collect();
                app.settings.fullscreen_manual_nav_wrap = wrap;
                let current = if forward { 3 } else { 0 };
                app.fullscreen_idx = Some(current);
                let delta = if forward { 1 } else { -1 };
                assert!(matches!(
                    app.spread_page_nav(delta),
                    crate::ui_fullscreen::FsPageNav::Delta(_)
                ));
                let (candidates, count, _) = app.capture_manual_media_request_for_test(|app| {
                    app.navigate_native_video_fullscreen(&ctx, current, delta);
                });
                let expected = if !wrap {
                    vec![]
                } else if forward {
                    vec![0, 1, 2]
                } else {
                    vec![3, 2, 1]
                };
                assert_eq!(candidates, expected);
                assert_eq!(count, 1);
                assert!(!candidates.contains(&current));
            }
        }
    }
}

#[cfg(all(test, windows))]
mod rating_terminal_close_tests {
    use super::*;
    use crate::undo_stack::{RatingChange, TagChange, UndoEntry};

    fn rating_entry() -> UndoEntry {
        UndoEntry::Rating {
            changes: vec![RatingChange {
                path_key: "rating-terminal-page".to_owned(),
                source_path: std::path::PathBuf::from("rating-terminal-page.png"),
                meta: None,
                xmp_target: None,
                before: 3,
                after: 1,
            }],
            summary: "rating".to_owned(),
            origin: None,
        }
    }

    #[test]
    fn rating_terminal_effect_preserves_rating_history_and_membership_cursor() {
        for boundary in [
            FsMetadataBoundary::RatingMembership,
            FsMetadataBoundary::Manual,
        ] {
            for stage in 0..3 {
                let mut app = crate::app::tests::phase_c_support::setup_app();
                app.items = vec![
                    GridItem::Image(app.tmp.path().join("grid.png")),
                    GridItem::Image(app.tmp.path().join("reader.png")),
                ];
                app.visible_indices = vec![0, 1];
                app.thumbnails = vec![ThumbnailState::Pending; 2];
                app.image_metas = vec![None; 2];
                app.selected = Some(0);
                app.fullscreen_idx = Some(1);
                app.viewer_presentation = ViewerPresentation::Fullscreen;
                app.settings.rating_filter = [true; 6];
                app.meta_undo.push(rating_entry());
                app.meta_undo.push(UndoEntry::Tag {
                    changes: vec![TagChange {
                        path: std::path::PathBuf::from("tag.png"),
                        tag_sidecar: None,
                        before: vec![],
                        after: vec!["tag".to_owned()],
                    }],
                    summary: "tag".to_owned(),
                });
                app.meta_undo.push_redo(rating_entry());
                app.video_presentation_transition
                    .reset_stable(ViewerPresentation::Fullscreen);
                let request_id = app.video_presentation_transition.request_transition(
                    ViewerPresentation::MainWindow,
                    false,
                    false,
                    0,
                    None,
                    None,
                );
                app.video_presentation_transition.take_effects();
                app.video_presentation_transition.drive();
                if stage >= 1 {
                    assert!(matches!(
                        app.video_presentation_transition.take_effects().as_slice(),
                        [PresentationTransitionEffect::PrepareNative { .. }]
                    ));
                    app.video_presentation_transition.dispatch(
                        PresentationTransitionEvent::NativeReady {
                            request_id,
                            candidate: PresentationCandidate {
                                presenter_hwnd: 0,
                                native_generation: 7,
                                host_hwnd: 0,
                                requires_retire: true,
                            },
                        },
                    );
                    app.video_presentation_transition.drive();
                }
                if stage >= 2 {
                    assert!(matches!(
                        app.video_presentation_transition.take_effects().as_slice(),
                        [PresentationTransitionEffect::PublishNative { .. }]
                    ));
                    app.video_presentation_transition.dispatch(
                        PresentationTransitionEvent::NativeCommitted {
                            request_id,
                            candidate_generation: 7,
                        },
                    );
                }
                assert!(app.video_presentation_transition.has_pending_effects());
                assert!(app.video_presentation_transition.is_transitioning());
                app.video_presentation_transition.dispatch(match boundary {
                    FsMetadataBoundary::Manual => PresentationTransitionEvent::TerminalClose,
                    FsMetadataBoundary::BookAppend(_) => {
                        unreachable!("this fixture only covers manual/rating boundaries")
                    }
                    FsMetadataBoundary::RatingMembership => {
                        PresentationTransitionEvent::TerminalCloseForRatingMembership
                    }
                });
                let ctx = egui::Context::default();
                assert_eq!(
                    app.execute_video_presentation_transition_effects(&ctx),
                    PresentationEffectsOutcome::ClosedFullscreen
                );
                assert_eq!(app.fullscreen_idx, None);
                assert!(!app.video_presentation_transition.is_transitioning());
                if boundary == FsMetadataBoundary::RatingMembership {
                    assert_eq!(
                        app.selected,
                        Some(0),
                        "membership cursor was replaced by old reader"
                    );
                    assert_eq!(app.meta_undo.undo_len(), 1);
                    assert_eq!(app.meta_undo.redo_len(), 1);
                    assert!(matches!(
                        app.meta_undo.peek_undo(),
                        Some(UndoEntry::Rating { .. })
                    ));
                } else {
                    assert_eq!(
                        app.selected,
                        Some(1),
                        "manual close no longer restores reader cursor"
                    );
                    assert_eq!(app.meta_undo.undo_len(), 0);
                    assert_eq!(app.meta_undo.redo_len(), 0);
                }
                assert_eq!(
                    app.execute_video_presentation_transition_effects(&ctx),
                    PresentationEffectsOutcome::DidNotClose,
                    "terminal effects were executed twice"
                );
            }
        }
    }
}

#[cfg(all(test, windows))]
mod iconic_thumbnail_tests {
    use super::main_iconic_video_source_enabled;

    #[test]
    fn main_iconic_video_source_is_only_for_in_main_video() {
        assert!(main_iconic_video_source_enabled(false, true, false));
        assert!(!main_iconic_video_source_enabled(true, true, false));
        assert!(!main_iconic_video_source_enabled(false, false, false));
        assert!(!main_iconic_video_source_enabled(false, true, true));
    }
}

#[cfg(all(test, windows))]
mod native_video_display_mode_toggle_tests {
    use super::*;

    #[test]
    fn chrome_suppression_native_explicit_close_is_idempotent_and_keeps_context_lock() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        app.fullscreen_idx = Some(0);
        app.fs_info_panel.locked = true;
        app.fs_info_panel.open = crate::ui_helpers::MetadataPanelOpenState::ByTouchHandle;
        app.fs_info_panel.hover_active = true;
        for _ in 0..2 {
            app.handle_native_video_output_event(
                &ctx,
                0,
                0,
                crate::video::NativeVideoOutputEvent::CloseInfoPanel,
            );
            assert!(app.fs_info_panel.locked);
            assert_eq!(
                app.fs_info_panel.open,
                crate::ui_helpers::MetadataPanelOpenState::Closed
            );
            assert!(!app.fs_info_panel.hover_active);
        }
    }

    #[test]
    fn chrome_suppression_music_vst_shell_close_info_reaches_handler_with_suppression_off_and_on() {
        for suppressed in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let ctx = egui::Context::default();
            app.fullscreen_idx = Some(0);
            app.viewer_presentation = ViewerPresentation::Fullscreen;
            app.music_vst_shell = Some(super::super::MusicVstShell {
                fs_idx: 0,
                activated: true,
            });
            app.show_vst3_manager = false;
            app.settings.fullscreen_side_panel_mode = crate::settings::FsSidePanelMode::ClickToShow;
            app.settings.fullscreen_chrome_suppression.info = suppressed;
            app.fs_info_panel.locked = suppressed;
            app.fs_info_panel.open = crate::ui_helpers::MetadataPanelOpenState::ByPointer;
            app.fs_info_panel.hover_active = true;
            app.fullscreen_tag_picker_open = true;
            for _ in 0..2 {
                app.handle_native_video_output_event(
                    &ctx,
                    0,
                    0,
                    crate::video::NativeVideoOutputEvent::CloseInfoPanel,
                );
                assert_eq!(app.fs_info_panel.locked, suppressed);
                assert_eq!(
                    app.fs_info_panel.open,
                    crate::ui_helpers::MetadataPanelOpenState::Closed,
                    "active music VST shell must route close even with suppression={suppressed}"
                );
                assert!(!app.fs_info_panel.hover_active);
                assert!(!app.fullscreen_tag_picker_open);
                assert!(!app.show_vst3_manager);
                assert!(app.music_vst_shell.is_some_and(|shell| shell.activated));
            }
        }
    }

    #[test]
    fn normalize_hud_navigation_music_vst_shell_keeps_navigation_gate_and_esc_exit() {
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let path = std::path::PathBuf::from("shell-scan.flac");
        app.fullscreen_idx = Some(0);
        let mut player =
            crate::video::VideoPlayer::stream_ready_disconnected_for_test(path.clone());
        player.set_opened_audio_stream_for_test(1, 0);
        app.fs_cache.insert(
            0,
            FsCacheEntry::Video {
                player: Box::new(player),
                load_seq: 0,
            },
        );
        let cancel = Arc::new(AtomicBool::new(false));
        app.normalize_state = Some(crate::app::normalize::NormalizeScanState {
            owner_context_id: app.projected_viewer_context_id(),
            fs_idx: 0,
            stream_index: 1,
            cancel: cancel.clone(),
            progress: Arc::new(crate::video::normalize_scanner::NormalizeScanProgress::default()),
            rx: std::sync::mpsc::channel().1,
            was_playing: false,
            file_path: path,
            target_lufs_milli: -14_000,
            provisional_applied: false,
            provisional_result: None,
            _join: std::thread::spawn(|| {}),
        });
        app.music_vst_shell = Some(super::super::MusicVstShell {
            fs_idx: 0,
            activated: true,
        });
        assert!(app.normalize_scan_is_modal_for_current_player(0));
        let key = |virtual_key| crate::video::native_window::NativeVideoKeyEvent {
            receipt: crate::mouse_seek_debug::test_receipt(1),
            virtual_key,
            scan_code: 0,
            extended: false,
            shift: false,
            ctrl: false,
            alt: false,
            repeat: false,
        };
        let before = app.input_seq;
        for (virtual_key, delta) in [(0x26, -1), (0x28, 1)] {
            assert_eq!(
                app.dispatch_native_video_key_event(&ctx, 0, key(virtual_key)),
                NativeVideoKeyOutcome::Blocked(NativeVideoKeyBlockReason::MusicVstShell)
            );
            app.handle_native_video_output_event(
                &ctx,
                0,
                0,
                crate::video::NativeVideoOutputEvent::NavigateItem {
                    delta,
                    via_wheel: false,
                },
            );
            assert_eq!(app.input_seq, before);
            assert!(app.music_vst_shell.is_some());
            assert!(!cancel.load(Ordering::Acquire));
        }
        assert_eq!(
            app.dispatch_native_video_key_event(&ctx, 0, key(0x1B)),
            NativeVideoKeyOutcome::FixedAction(NativeVideoFixedKeyAction::ExitMusicVstShell)
        );
        assert!(app.music_vst_shell.is_none());
        assert!(app.normalize_scan_is_modal_for_current_player(0));
        assert!(
            !cancel.load(Ordering::Acquire),
            "Esc exits shell without cancelling scan"
        );
    }

    /// V キーと overlay イベントは同じ 1 つの規則を呼ぶ。ここで固定するのはその規則で、
    /// 「両方の入口が同じ関数を通る」ことは、選ぶ関数がこれ 1 つしかないことが保証する。
    #[test]
    fn the_display_mode_key_picks_panorama_zoom_or_nothing() {
        assert_eq!(
            select_native_video_display_mode_toggle(true, true),
            NativeVideoDisplayModeToggle::Panorama
        );
        assert_eq!(
            select_native_video_display_mode_toggle(false, true),
            NativeVideoDisplayModeToggle::VideoZoom
        );
        assert_eq!(
            select_native_video_display_mode_toggle(false, false),
            NativeVideoDisplayModeToggle::NoOp
        );
    }
}

#[cfg(all(test, windows))]
mod close_return_target_admission_tests {
    use super::*;

    fn key(virtual_key: u32) -> crate::video::native_window::NativeVideoKeyEvent {
        crate::video::native_window::NativeVideoKeyEvent {
            receipt: crate::mouse_seek_debug::test_receipt(1),
            virtual_key,
            scan_code: 0,
            extended: false,
            shift: false,
            ctrl: false,
            alt: false,
            repeat: false,
        }
    }

    #[test]
    fn native_home_end_and_hud_targeting_share_folder_wait_admission() {
        for close_return in [false, true] {
            let ctx = egui::Context::default();
            let mut app = crate::app::setup_app_for_test();
            app.items = (0..3)
                .map(|idx| GridItem::Video(PathBuf::from(format!("C:/c5/{idx}.mp4"))))
                .collect();
            app.visible_indices = vec![0, 1, 2];
            app.fullscreen_idx = Some(1);
            app.selected = Some(1);
            if close_return {
                let presentation = app.capture_fullscreen_close_return_presentation().unwrap();
                app.begin_close_return_navigation_sequence(&presentation);
            } else {
                app.begin_fs_folder_navigation_sequence(&ctx, 1);
            }
            for virtual_key in [0x24, 0x23] {
                app.dispatch_native_video_key_event(&ctx, 1, key(virtual_key));
                assert_eq!(app.fullscreen_idx, Some(1));
                assert_eq!(app.selected, Some(1));
                assert!(app.native_video_fast_swap_pending.is_none());
                assert!(app.native_video_source_swap_pending.is_none());
            }
            for delta in [-1, 1] {
                app.handle_native_video_output_event(
                    &ctx,
                    1,
                    0,
                    crate::video::NativeVideoOutputEvent::NavigateItem {
                        delta,
                        via_wheel: false,
                    },
                );
                assert_eq!(app.fullscreen_idx, Some(1));
                assert_eq!(app.selected, Some(1));
                assert!(app.native_video_deferred_nav_delta.is_none());
            }
            assert!(
                app.native_video_target_admission_allowed(
                    NativeVideoTargetAdmission::AcceptedContinuation
                ),
                "EOF and accepted asynchronous targets do not re-enter new-input admission"
            );
        }
    }

    #[test]
    fn native_wait_gate_keeps_unblocked_inputs_and_swap_delta_coalescing() {
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.items = vec![GridItem::Video(PathBuf::from("C:/c5/source.mp4"))];
        app.visible_indices = vec![0];
        app.fullscreen_idx = Some(0);
        assert!(app.native_video_target_admission_allowed(NativeVideoTargetAdmission::NewInput));
        for virtual_key in [0x24, 0x23] {
            assert!(matches!(
                app.dispatch_native_video_key_event(&ctx, 0, key(virtual_key)),
                NativeVideoKeyOutcome::Action(KeyAction::FsJumpFirst | KeyAction::FsJumpLast)
            ));
        }
        let now = std::time::Instant::now();
        app.native_video_fast_swap_pending = Some(NativeVideoFastSwapPending {
            target_idx: 0,
            target_path: PathBuf::from("C:/c5/source.mp4"),
            source_epoch: 1,
            started_at: now,
            deadline: now + std::time::Duration::from_secs(2),
            parked_live_window_id: None,
        });
        app.navigate_native_video_fullscreen(&ctx, 0, 1);
        assert_eq!(app.native_video_deferred_nav_delta, Some(1));
        app.navigate_native_video_fullscreen(&ctx, 0, -1);
        assert_eq!(app.native_video_deferred_nav_delta, Some(-1));
        assert_eq!(app.fullscreen_idx, Some(0));
    }

    #[test]
    fn native_unblocked_home_end_and_hud_choose_real_targets_from_middle_item() {
        for (input, expected) in [("home", 0), ("end", 2), ("hud-prev", 0), ("hud-next", 2)] {
            let ctx = egui::Context::default();
            let mut app = crate::app::setup_app_for_test();
            let first = app.tmp.path().join("first.png");
            let last = app.tmp.path().join("last.png");
            for path in [&first, &last] {
                image::RgbImage::new(4, 8).save(path).unwrap();
            }
            // Image targets exercise the real selection/open handoff without a
            // decoder, native presenter, HWND, or desktop input in this test.
            app.items = vec![
                GridItem::Image(first),
                GridItem::Video(app.tmp.path().join("middle.mp4")),
                GridItem::Image(last),
            ];
            app.visible_indices = vec![0, 1, 2];
            app.image_metas = vec![None; 3];
            app.thumbnails = vec![ThumbnailState::Pending; 3];
            app.fullscreen_idx = Some(1);
            app.selected = Some(1);
            app.settings.detached_viewer_enabled = false;
            app.settings.detached_viewer_open_images_in_window = false;
            app.viewer_presentation = ViewerPresentation::MainWindow;
            assert!(!app.fs_nav_is_locked());
            assert!(!app.fs_navigation_sequence_blocks_new_target());
            if input == "home" || input == "end" {
                let virtual_key = if input == "home" { 0x24 } else { 0x23 };
                let action = if input == "home" {
                    KeyAction::FsJumpFirst
                } else {
                    KeyAction::FsJumpLast
                };
                assert!(
                    matches!(app.dispatch_native_video_key_event(&ctx, 1, key(virtual_key)),
                    NativeVideoKeyOutcome::Action(actual) if actual == action)
                );
            } else {
                let delta = if input == "hud-prev" { -1 } else { 1 };
                app.handle_native_video_output_event(
                    &ctx,
                    1,
                    0,
                    crate::video::NativeVideoOutputEvent::NavigateItem {
                        delta,
                        via_wheel: false,
                    },
                );
                // The resolver may finish in this same event. If still queued,
                // verify the requested target direction before its adoption.
                if let Some(request) = app.media_navigation_pending.as_ref() {
                    assert!(matches!(&request.action,
                        MediaNavigationAction::Manual { fs_idx: 1, delta: requested, landing: ManualMediaNavigationLanding::NativeVideo }
                            if *requested == delta));
                }
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
                while app.media_navigation_pending.is_some() {
                    app.poll_media_navigation_pending(&ctx);
                    assert!(
                        std::time::Instant::now() < deadline,
                        "{input} target did not settle"
                    );
                    std::thread::yield_now();
                }
            }
            assert_eq!(
                app.fullscreen_idx,
                Some(expected),
                "{input} requested target"
            );
            assert_eq!(app.selected, Some(expected), "{input} mirrored selection");
            assert!(app.native_video_deferred_nav_delta.is_none());
        }
    }
}

#[cfg(all(test, windows))]
mod configurable_video_seek_dispatch_tests {
    use super::*;

    fn enable_native_seek_script(app: &mut App, idx: usize) {
        use crate::operation_script::{CompiledOperationScript, OperationScriptState};
        app.settings.operation_script_enabled = true;
        app.operation_script.state = OperationScriptState::Ready(Box::new(
            CompiledOperationScript::compile(
                "fn slots() { [#{slot:1,label:\"seek\",run:\"entry\"}] }\nfn entry(s) { [\"VideoSeekBackSmall\"] }",
            ).unwrap(),
        ));
        if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&idx) {
            if player.native_source_epoch().is_none() {
                player.configure_native_timing_for_test(100.0, 300.0, false, false);
            }
        }
        assert!(app.is_native_video_script_surface());
    }

    fn set_native_script_action(app: &mut App, idx: usize, action: KeyAction) {
        use crate::operation_script::{CompiledOperationScript, OperationScriptState};
        enable_native_seek_script(app, idx);
        let source = format!(
            "fn slots() {{ [#{{slot:1,label:\"parity\",run:\"entry\"}}] }}\nfn entry(s) {{ [\"{}\"] }}",
            action.ini_name(),
        );
        app.operation_script.state = OperationScriptState::Ready(Box::new(
            CompiledOperationScript::compile(&source).unwrap(),
        ));
    }

    fn run_native_action_script(app: &mut App, ctx: &egui::Context) -> bool {
        match app.run_script_slot(
            ctx,
            1,
            super::super::operation_script_runtime::ScriptInputSurface::Viewer,
            false,
        ) {
            super::super::operation_script_runtime::ScriptRunResult::NativeVideo {
                rejected,
                ..
            } => !rejected,
            _ => panic!("native script returned egui postprocessing"),
        }
    }

    fn native_control_state(
        app: &App,
        idx: usize,
    ) -> (bool, f64, bool, f64, bool, crate::settings::VideoLoopMode) {
        let player = app.fs_video_player(idx).unwrap();
        (
            player.intent_playing(),
            player.volume(),
            player.is_muted(),
            app.settings.video_volume,
            app.settings.video_muted,
            app.settings.video_loop_mode,
        )
    }

    #[test]
    fn operation_script_native_controls_match_vk_shared_and_script_execution() {
        for action in [
            KeyAction::VideoPlayPause,
            KeyAction::VideoMute,
            KeyAction::VideoVolumeUp,
            KeyAction::VideoVolumeDown,
            KeyAction::VideoLoop,
            KeyAction::VideoSeekStart,
        ] {
            let mut results = Vec::new();
            // AppTestEnv owns the global data-dir override lock until drop. Compare
            // captured observations, keeping only one fixture alive at a time.
            for route in ["key", "shared", "script"] {
                let (mut app, idx) = setup_seek_app();
                set_native_script_action(&mut app, idx, action);
                app.settings.audio_normalize_enabled = false;
                app.keymap = crate::keymap::Keymap::from_ini_str(&format!(
                    "[FsVideo]\n{} = F16\n",
                    action.ini_name()
                ));
                let ctx = egui::Context::default();
                match route {
                    "key" => assert_eq!(
                        app.dispatch_native_video_key_event(
                            &ctx,
                            idx,
                            native_key(0x7f, false, false)
                        ),
                        NativeVideoKeyOutcome::Action(action)
                    ),
                    "shared" => assert!(matches!(
                        app.execute_video_key_action(
                            &ctx,
                            idx,
                            action,
                            VideoKeyActionSurface::Native
                        ),
                        VideoKeyActionResult::Accepted(_)
                    )),
                    _ => assert!(run_native_action_script(&mut app, &ctx), "{action:?}"),
                }
                results.push(native_control_state(&app, idx));
                if action == KeyAction::VideoSeekStart {
                    assert_eq!(player_seek_base(&app, idx), 0.0);
                }
            }
            assert_eq!(results[0], results[1], "{action:?}");
            assert_eq!(results[0], results[2], "{action:?}");
        }
    }

    #[test]
    fn operation_script_native_capture_strip_and_navigation_refusals_match_vk_shared_and_script() {
        for action in [
            KeyAction::VideoCapture,
            KeyAction::VideoSeekStripToggle,
            KeyAction::VideoPrevFile,
            KeyAction::VideoNextFile,
        ] {
            for route in ["key", "shared", "script"] {
                let (mut app, idx) = setup_seek_app();
                set_native_script_action(&mut app, idx, action);
                if action == KeyAction::VideoCapture {
                    app.capture_pending = Some(super::super::CapturePending {
                        rx: std::sync::mpsc::channel().1,
                    });
                } else if action == KeyAction::VideoSeekStripToggle {
                    app.fs_video_player(idx).unwrap().set_seek_strip_material_availability(
                        crate::video::seek_strip::SeekStripMaterialAvailability::Unavailable(
                            crate::video::seek_strip::StripAxisUnavailableReason::KeyframesTooSparse));
                } else {
                    app.fs_nav_locked_gen = Some(app.items_generation);
                }
                app.keymap = crate::keymap::Keymap::from_ini_str(&format!(
                    "[FsVideo]\n{} = F16\n",
                    action.ini_name()
                ));
                let ctx = egui::Context::default();
                match route {
                    "key" => assert_eq!(
                        app.dispatch_native_video_key_event(
                            &ctx,
                            idx,
                            native_key(0x7f, false, false)
                        ),
                        NativeVideoKeyOutcome::Action(action)
                    ),
                    "shared" => assert!(
                        matches!(
                            app.execute_video_key_action(
                                &ctx,
                                idx,
                                action,
                                VideoKeyActionSurface::Native
                            ),
                            VideoKeyActionResult::Rejected
                        ),
                        "{action:?}"
                    ),
                    _ => assert!(!run_native_action_script(&mut app, &ctx), "{action:?}"),
                }
                assert_eq!(app.fullscreen_idx, Some(idx));
                assert_eq!(player_seek_base(&app, idx), 100.0);
                assert_eq!(
                    app.capture_pending.is_some(),
                    action == KeyAction::VideoCapture
                );
                assert!(app.media_navigation_pending.is_none());
            }
        }
    }

    #[test]
    fn operation_script_native_close_is_completed_for_vk_shared_and_script() {
        for route in ["key", "shared", "script"] {
            let (mut app, idx) = setup_seek_app();
            set_native_script_action(&mut app, idx, KeyAction::VideoCloseFullscreen);
            app.keymap =
                crate::keymap::Keymap::from_ini_str("[FsVideo]\nVideoCloseFullscreen = F16\n");
            let ctx = egui::Context::default();
            match route {
                "key" => assert_eq!(
                    app.dispatch_native_video_key_event(&ctx, idx, native_key(0x7f, false, false)),
                    NativeVideoKeyOutcome::Action(KeyAction::VideoCloseFullscreen)
                ),
                "shared" => assert!(
                    matches!(app.execute_video_key_action(&ctx, idx, KeyAction::VideoCloseFullscreen, VideoKeyActionSurface::Native), VideoKeyActionResult::Accepted(action) if !action.navigation_already_accepted())
                ),
                _ => assert!(run_native_action_script(&mut app, &ctx)),
            }
            assert!(app.fullscreen_idx.is_none(), "{route}");
        }
    }

    #[test]
    fn operation_script_native_rating_families_match_vk_shared_and_script() {
        use super::super::book_materialization::{BookScope, ProjectionRecipe};
        for action in [
            KeyAction::RatingItem4,
            KeyAction::RatingItemClear,
            KeyAction::RatingItemStepUp,
            KeyAction::RatingItemStepDown,
            KeyAction::RatingContainer4,
            KeyAction::RatingContainerClear,
            KeyAction::RatingContainerStepUp,
            KeyAction::RatingContainerStepDown,
            KeyAction::RatingBookPreferred4,
            KeyAction::RatingBookPreferredClear,
            KeyAction::RatingBookPreferredStepUp,
            KeyAction::RatingBookPreferredStepDown,
        ] {
            let mut results = Vec::new();
            for route in ["key", "shared", "script"] {
                let (mut app, idx) = setup_seek_app();
                set_native_script_action(&mut app, idx, action);
                let folder = PathBuf::from(r"C:\clips");
                app.current_folder = Some(folder.clone());
                app.projection_recipe =
                    ProjectionRecipe::Book(BookScope::ImageFolder(folder.clone()));
                let item_key = app.rating_path_key(idx).unwrap();
                let book_key = crate::adjustment_db::normalize_path(&folder);
                app.rating_db.as_ref().unwrap().set(&item_key, 3).unwrap();
                app.rating_db.as_ref().unwrap().set(&book_key, 3).unwrap();
                app.rating_cache.clear();
                app.container_rating_state =
                    crate::app::container_rating::ContainerRatingState::Empty;
                app.keymap = crate::keymap::Keymap::from_ini_str(&format!(
                    "[Rating]\n{} = F16\n",
                    action.ini_name()
                ));
                let ctx = egui::Context::default();
                match route {
                    "key" => assert!(matches!(
                        app.dispatch_native_video_key_event(
                            &ctx,
                            idx,
                            native_key(0x7f, false, false)
                        ),
                        NativeVideoKeyOutcome::FixedAction(_)
                    )),
                    "shared" => assert!(
                        matches!(
                            app.execute_video_key_action(
                                &ctx,
                                idx,
                                action,
                                VideoKeyActionSurface::Native
                            ),
                            VideoKeyActionResult::Accepted(_)
                        ),
                        "{action:?}"
                    ),
                    _ => assert!(run_native_action_script(&mut app, &ctx), "{action:?}"),
                }
                results.push((
                    app.rating_db.as_ref().unwrap().get(&item_key),
                    app.rating_db.as_ref().unwrap().get(&book_key),
                    app.meta_undo.undo_len(),
                ));
            }
            assert_eq!(results[0], results[1], "{action:?}");
            assert_eq!(results[0], results[2], "{action:?}");
        }
    }

    #[test]
    fn operation_script_native_image_scoped_copies_are_rejected_before_any_script_effect() {
        use crate::operation_script::{CompiledOperationScript, OperationScriptState};
        for action in [
            KeyAction::FsCopyPath,
            KeyAction::FsCopyFileName,
            KeyAction::FsCopyImage,
        ] {
            let (mut app, idx) = setup_seek_app();
            enable_native_seek_script(&mut app, idx);
            let source = format!(
                "fn slots() {{ [#{{slot:1,label:\"scope\",run:\"entry\"}}] }}\nfn entry(s) {{ [\"VideoMute\",\"{}\"] }}",
                action.ini_name(),
            );
            app.operation_script.state = OperationScriptState::Ready(Box::new(
                CompiledOperationScript::compile(&source).unwrap(),
            ));
            let muted = app.fs_video_player(idx).unwrap().is_muted();
            let settings_muted = app.settings.video_muted;
            let ctx = egui::Context::default();
            assert!(!run_native_action_script(&mut app, &ctx), "{action:?}");
            assert_eq!(app.fs_video_player(idx).unwrap().is_muted(), muted);
            assert_eq!(app.settings.video_muted, settings_muted);
            assert!(ctx.output(|output| output.commands.is_empty()));
            assert!(
                app.fs_feedback_toast
                    .as_ref()
                    .is_some_and(|toast| toast.0.contains(action.ini_name())),
                "scope refusal must identify {action:?}"
            );
            assert!(matches!(
                app.execute_video_key_action(&ctx, idx, action, VideoKeyActionSurface::Native),
                VideoKeyActionResult::Rejected
            ));
            assert!(ctx.output(|output| output.commands.is_empty()));
        }
    }

    #[test]
    fn operation_script_native_positioned_ring_and_gesture_recognize_then_execute_once() {
        use crate::ring_shortcut::{
            MouseGestureBinding, MouseGestureDirection, RightDragMode, RingActionId,
        };
        use crate::video::native_window::{
            NativeVideoMouseButton, NativeVideoMouseEvent, NativeVideoWindowEvent,
        };
        for mode in [RightDragMode::RingShortcut, RightDragMode::MouseGesture] {
            let (mut app, idx, source_epoch, owner) = setup_mouse_hold_app();
            enable_native_seek_script(&mut app, idx);
            app.settings.ring_shortcuts.right_drag_video = Some(mode.clone());
            app.settings
                .ring_shortcuts
                .video
                .slots
                .fill(RingActionId::ScriptSlot1);
            app.settings.ring_shortcuts.mouse_gestures_video.bindings =
                vec![MouseGestureBinding::new(
                    vec![MouseGestureDirection::Right],
                    RingActionId::ScriptSlot1,
                )];
            let ctx = egui::Context::default();
            route_native_mouse_button(
                &mut app,
                &ctx,
                idx,
                source_epoch,
                native_extra_mouse_event(1, owner, NativeVideoMouseButton::Right, true, false),
            );
            assert!(
                app.mouse_ring_flick.is_some() || app.mouse_gesture.is_some(),
                "{mode:?}"
            );
            app.handle_native_video_window_event(
                &ctx,
                idx,
                NativeVideoWindowEvent::MouseMove(NativeVideoMouseEvent {
                    x: 240,
                    y: 80,
                    shift: false,
                    ctrl: false,
                }),
            );
            assert_eq!(
                player_seek_base(&app, idx),
                100.0,
                "recognition must wait for release: {mode:?}"
            );
            let mut release =
                native_extra_mouse_event(2, owner, NativeVideoMouseButton::Right, false, false);
            release.x = 240;
            route_native_mouse_button(&mut app, &ctx, idx, source_epoch, release);
            assert_eq!(player_seek_base(&app, idx), 97.0, "{mode:?}");
            assert!(app.mouse_ring_flick.is_none() && app.mouse_gesture.is_none());
            assert!(app.fs_context_menu_idx.is_none());
            assert!(app.mouse_ring_nav.is_none());
        }
    }

    #[test]
    fn operation_script_native_slot_key_runs_once_and_rejects_repeat() {
        let (mut app, idx) = setup_seek_app();
        enable_native_seek_script(&mut app, idx);
        app.keymap = crate::keymap::Keymap::from_ini_str("[Global]\nScriptSlot1 = F16\n");
        let ctx = egui::Context::default();
        let first = native_key(0x7f, false, false);
        assert_eq!(
            app.dispatch_native_video_key_event(&ctx, idx, first),
            NativeVideoKeyOutcome::Action(KeyAction::ScriptSlot1)
        );
        assert_eq!(player_seek_base(&app, idx), 97.0);
        app.dispatch_native_video_key_event(
            &ctx,
            idx,
            crate::video::native_window::NativeVideoKeyEvent {
                repeat: true,
                ..first
            },
        );
        assert_eq!(player_seek_base(&app, idx), 97.0);
        app.dispatch_native_video_key_event(&ctx, idx, first);
        assert_eq!(player_seek_base(&app, idx), 94.0);
    }

    #[test]
    fn script_939_native_screen_slot_precedes_global_runs_once_and_rejects_repeat() {
        let (mut app, idx) = setup_seek_app();
        enable_native_seek_script(&mut app, idx);
        app.operation_script.state = crate::operation_script::OperationScriptState::Ready(Box::new(
            crate::operation_script::CompiledOperationScript::compile(
                r#"fn slots() { [#{slot:1,label:"global",run:"back"}, #{slot:20,label:"screen",run:"forward"}] }
                fn back(s) { ["VideoSeekBackSmall"] }
                fn forward(s) { ["VideoSeekForwardSmall"] }"#,
            ).unwrap(),
        ));
        app.keymap = crate::keymap::Keymap::from_ini_str(
            "[Global]\nScriptSlot1 = F16\n[FsVideo]\nFsVideoScriptSlot20 = F16\n",
        );
        let ctx = egui::Context::default();
        let first = native_key(0x7f, false, false);
        assert_eq!(
            app.dispatch_native_video_key_event(&ctx, idx, first),
            NativeVideoKeyOutcome::Action(KeyAction::FsVideoScriptSlot20)
        );
        assert_eq!(player_seek_base(&app, idx), 103.0);
        app.dispatch_native_video_key_event(
            &ctx,
            idx,
            crate::video::native_window::NativeVideoKeyEvent {
                repeat: true,
                ..first
            },
        );
        assert_eq!(player_seek_base(&app, idx), 103.0);
        app.dispatch_native_video_key_event(&ctx, idx, first);
        assert_eq!(player_seek_base(&app, idx), 106.0);
    }

    #[test]
    fn script_939_native_foreign_screen_slot_preserves_video_action_and_existing_prefix() {
        let (mut app, idx) = setup_seek_app();
        enable_native_seek_script(&mut app, idx);
        let ctx = egui::Context::default();
        for foreign in [
            "[FsImage]\nFsImageScriptSlot1 = F16\n",
            "[Grid]\nGridScriptSlot1 = F16\n",
        ] {
            app.keymap = crate::keymap::Keymap::from_ini_str(&format!(
                "{foreign}[FsVideo]\nVideoSeekForwardSmall = F16\n"
            ));
            let before = player_seek_base(&app, idx);
            assert_eq!(
                app.dispatch_native_video_key_event(&ctx, idx, native_key(0x7f, false, false)),
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekForwardSmall)
            );
            assert_eq!(player_seek_base(&app, idx), before + 3.0);
        }
        app.keymap = crate::keymap::Keymap::from_ini_str(
            "[FsVideo]\nFsVideoScriptSlot1 = F16\nVideoPlayPause = F16\n",
        );
        let before = player_seek_base(&app, idx);
        assert_eq!(
            app.dispatch_native_video_key_event(&ctx, idx, native_key(0x7f, false, false)),
            NativeVideoKeyOutcome::Action(KeyAction::VideoPlayPause)
        );
        assert_eq!(player_seek_base(&app, idx), before);
    }

    #[test]
    fn operation_script_native_slot_does_not_preempt_the_existing_prefix() {
        let (mut app, idx) = setup_seek_app();
        enable_native_seek_script(&mut app, idx);
        app.keymap = crate::keymap::Keymap::from_ini_str(
            "[Global]\nScriptSlot1 = F16\n[FsVideo]\nVideoPlayPause = F16\n",
        );
        let ctx = egui::Context::default();
        assert_eq!(
            app.dispatch_native_video_key_event(&ctx, idx, native_key(0x7f, false, false)),
            NativeVideoKeyOutcome::Action(KeyAction::VideoPlayPause)
        );
        assert_eq!(player_seek_base(&app, idx), 100.0);
    }

    #[test]
    fn operation_script_native_browser_assignment_rejects_only_repeats() {
        use crate::ring_shortcut::{MouseButtonSlot, RingActionId};
        let (mut app, idx) = setup_seek_app();
        enable_native_seek_script(&mut app, idx);
        set_video_mouse_action(&mut app, MouseButtonSlot::Back, RingActionId::ScriptSlot1);
        let ctx = egui::Context::default();
        let first = native_key(0xa6, false, false);
        app.dispatch_native_video_key_event(&ctx, idx, first);
        assert_eq!(player_seek_base(&app, idx), 97.0);
        app.dispatch_native_video_key_event(
            &ctx,
            idx,
            crate::video::native_window::NativeVideoKeyEvent {
                repeat: true,
                ..first
            },
        );
        assert_eq!(player_seek_base(&app, idx), 97.0);
    }

    #[test]
    fn operation_script_native_xbutton_double_click_and_middle_use_one_press_owner() {
        use crate::ring_shortcut::{MouseButtonSlot, RingActionId};
        use crate::video::native_window::NativeVideoMouseButton;
        let (mut app, idx, source_epoch, owner) = setup_mouse_hold_app();
        enable_native_seek_script(&mut app, idx);
        set_video_mouse_action(&mut app, MouseButtonSlot::Back, RingActionId::ScriptSlot1);
        set_video_mouse_action(&mut app, MouseButtonSlot::Middle, RingActionId::ScriptSlot1);
        let ctx = egui::Context::default();
        for (receipt, down, double_click) in [
            (1, true, false),
            (2, false, false),
            (3, true, true),
            (4, false, false),
        ] {
            route_native_mouse_button(
                &mut app,
                &ctx,
                idx,
                source_epoch,
                native_extra_mouse_event(
                    receipt,
                    owner,
                    NativeVideoMouseButton::Extra1,
                    down,
                    double_click,
                ),
            );
        }
        assert_eq!(player_seek_base(&app, idx), 94.0);
        assert!(
            app.native_video_mouse_seek_holds.back.is_none(),
            "script slots must never arm seek repetition"
        );
        for (receipt, down) in [(5, true), (6, false)] {
            route_native_mouse_button(
                &mut app,
                &ctx,
                idx,
                source_epoch,
                native_extra_mouse_event(
                    receipt,
                    owner,
                    NativeVideoMouseButton::Middle,
                    down,
                    false,
                ),
            );
        }
        assert_eq!(player_seek_base(&app, idx), 91.0);
    }

    #[test]
    fn operation_script_native_overlay_ownership_blocks_before_execution() {
        let (mut app, idx) = setup_seek_app();
        enable_native_seek_script(&mut app, idx);
        let ctx = egui::Context::default();
        for (text, modal) in [(true, false), (false, true)] {
            if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get(&idx) {
                player.set_native_overlay_input_routing_for_test(
                    crate::video::native_presenter::NativeOverlayInputRouting {
                        text_input_active: text,
                        modal_dialog_active: modal,
                        ..Default::default()
                    },
                );
            }
            assert!(app.native_video_script_input_blocked());
            assert!(!app.native_video_script_action_admitted(idx, KeyAction::VideoSeekBackSmall));
            app.run_script_slot(
                &ctx,
                1,
                super::super::operation_script_runtime::ScriptInputSurface::Viewer,
                false,
            );
            assert_eq!(player_seek_base(&app, idx), 100.0);
        }
    }

    #[test]
    fn operation_script_native_shared_seek_matches_vk_handler_and_refuses_unknown_action() {
        for (action, vk, shift, ctrl) in [
            (KeyAction::VideoSeekBackSmall, 0x25, true, false),
            (KeyAction::VideoSeekForwardSmall, 0x27, true, false),
            (KeyAction::VideoSeekBackMedium, 0x7c, false, false),
            (KeyAction::VideoSeekForwardMedium, 0x7d, false, false),
            (KeyAction::VideoSeekBackLarge, 0x25, false, true),
            (KeyAction::VideoSeekForwardLarge, 0x27, false, true),
            (KeyAction::VideoSeekStart, 0x57, false, false),
        ] {
            let mut positions = Vec::new();
            for route in ["key", "shared", "script"] {
                let (mut app, idx) = setup_seek_app();
                let ctx = egui::Context::default();
                match route {
                    "key" => assert_eq!(
                        app.dispatch_native_video_key_event(&ctx, idx, native_key(vk, shift, ctrl)),
                        NativeVideoKeyOutcome::Action(action)
                    ),
                    "shared" => assert!(matches!(
                        app.execute_video_key_action(
                            &ctx,
                            idx,
                            action,
                            VideoKeyActionSurface::Native
                        ),
                        VideoKeyActionResult::Accepted(_)
                    )),
                    _ => {
                        set_native_script_action(&mut app, idx, action);
                        assert!(run_native_action_script(&mut app, &ctx));
                    }
                }
                positions.push(player_seek_base(&app, idx));
            }
            assert_eq!(positions[0], positions[1], "{action:?}");
            assert_eq!(positions[0], positions[2], "{action:?}");
        }
        let (mut app, idx) = setup_seek_app();
        assert!(matches!(
            app.execute_video_key_action(
                &egui::Context::default(),
                idx,
                KeyAction::VideoExternalPlayer,
                VideoKeyActionSurface::Native
            ),
            VideoKeyActionResult::Rejected
        ));
        assert_eq!(player_seek_base(&app, idx), 100.0);
    }

    #[test]
    fn list_order_native_dispatch_starts_the_captured_book_order_worker() {
        let (mut app, idx) = setup_seek_app();
        let root = app.tmp.path().join("native-list-order");
        let first = root.join("z-first");
        let next = root.join("a-next");
        for folder in [&first, &next] {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(folder.join("page.png"), b"page").unwrap();
        }
        app.current_folder = Some(first.clone());
        app.top_level_grid_view
            .replace_surface(top_level_grid_view::TopLevelGridSurface::Folder);
        app.list_order = Some(Arc::new(ListOrderSnapshot {
            owner: app.viewer_context_main(),
            scope: ListOrderScope::Folder,
            entries: [first, next.clone()]
                .into_iter()
                .map(|path| ListOrderEntry {
                    path,
                    kind: ListOrderEntryKind::Folder,
                })
                .collect::<Vec<_>>()
                .into(),
        }));
        let ctx = egui::Context::default();
        assert_eq!(
            app.dispatch_native_video_key_event(&ctx, idx, native_key(0x28, true, true)),
            NativeVideoKeyOutcome::Action(KeyAction::FsListOrderNext)
        );
        let pending = app
            .folder_nav_pending
            .take()
            .expect("native action starts traversal");
        assert!(matches!(
            pending.mode,
            FolderNavMode::ListOrder { from_index: 0, .. }
        ));
        let result = pending
            .rx
            .recv_timeout(std::time::Duration::from_secs(15))
            .expect("native navigation worker");
        assert_eq!(result.target.unwrap().logical_source(), next);
        assert!(result.hit_image_folder);
    }

    #[test]
    fn video_rotation_1039_native_keys_update_database_deliver_and_ignore_repeat() {
        use crate::rotation_db::Rotation;
        let (mut app, idx) = setup_seek_app();
        let ctx = egui::Context::default();
        let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&idx) else {
            panic!("video");
        };
        let probe = player.install_native_ui_probe_for_test();
        app.video_zoom_state = Some(crate::video::zoom_view::VideoZoomState::new());
        for (shift, action, rotation) in [
            (false, KeyAction::VideoRotateCw, Rotation::Cw90),
            (true, KeyAction::VideoRotateCcw, Rotation::None),
        ] {
            let key = native_key(0x52, shift, false);
            assert_eq!(
                app.resolve_native_video_key_action(idx, &key, false, false),
                Some(action)
            );
            assert_eq!(
                app.dispatch_native_video_key_event(&ctx, idx, key),
                NativeVideoKeyOutcome::Action(action)
            );
            assert_eq!(app.get_rotation(idx), rotation);
            let path_key = app.rotation_key_for_idx(idx).unwrap();
            assert_eq!(
                app.rotation_db
                    .as_ref()
                    .unwrap()
                    .get_key(&path_key)
                    .unwrap_or_default(),
                rotation
            );
            assert_eq!(probe.drain_video_rotation_commands(), vec![(0, rotation)]);
            assert!(app.video_zoom_state.is_none());
            let repeated = crate::video::native_window::NativeVideoKeyEvent {
                repeat: true,
                ..key
            };
            assert_eq!(
                app.dispatch_native_video_key_event(&ctx, idx, repeated),
                NativeVideoKeyOutcome::NoMatch
            );
            assert!(probe.drain_video_rotation_commands().is_empty());
        }
        let rows = app
            .keymap
            .command_display_rows_for_active_scopes(crate::keymap::FS_VIDEO_ACTIVE_SCOPES, false);
        for action in [KeyAction::VideoRotateCw, KeyAction::VideoRotateCcw] {
            assert!(App::native_video_help_includes_row(
                rows.iter().find(|row| row.spec.action == action).unwrap()
            ));
        }
    }

    #[test]
    fn display_mirror_1039_native_handler_and_help_use_custom_shared_action() {
        let (mut app, idx) = setup_seek_app();
        let ctx = egui::Context::default();
        app.keymap =
            crate::keymap::Keymap::from_ini_str("[FsCommon]\nFsDisplayMirrorToggle = F16\n");
        let key = native_key(0x7f, false, false);
        assert_eq!(
            app.resolve_native_video_key_action(idx, &key, false, false),
            Some(KeyAction::FsDisplayMirrorToggle)
        );
        assert_eq!(
            app.dispatch_native_video_key_event(&ctx, idx, key),
            NativeVideoKeyOutcome::Action(KeyAction::FsDisplayMirrorToggle)
        );
        assert!(app.display_mirror.is_enabled());
        let repeat = crate::video::native_window::NativeVideoKeyEvent {
            repeat: true,
            ..key
        };
        assert_eq!(
            app.dispatch_native_video_key_event(&ctx, idx, repeat),
            NativeVideoKeyOutcome::NoMatch
        );
        assert!(app.display_mirror.is_enabled());
        let rows = app
            .keymap
            .command_display_rows_for_active_scopes(crate::keymap::FS_VIDEO_ACTIVE_SCOPES, false);
        let row = rows
            .iter()
            .find(|row| row.spec.action == KeyAction::FsDisplayMirrorToggle)
            .unwrap();
        assert!(App::native_video_help_includes_row(row));
    }

    #[test]
    fn list_order_native_keys_dispatch_defaults_and_overrides_without_repeats() {
        let ctx = egui::Context::default();
        for (bindings, prev, next) in [
            (
                "[FsCommon]\n",
                native_key(0x26, true, true),
                native_key(0x28, true, true),
            ),
            (
                "[FsCommon]\nFsListOrderPrev = F16\nFsListOrderNext = F17\n",
                native_key(0x7f, false, false),
                native_key(0x80, false, false),
            ),
        ] {
            let (mut app, idx) = setup_seek_app();
            app.keymap = crate::keymap::Keymap::from_ini_str(bindings);
            for (action, key) in [
                (KeyAction::FsListOrderPrev, prev),
                (KeyAction::FsListOrderNext, next),
            ] {
                assert_eq!(
                    app.resolve_native_video_key_action(idx, &key, false, false),
                    Some(action)
                );
                assert_eq!(
                    app.dispatch_native_video_key_event(&ctx, idx, key),
                    NativeVideoKeyOutcome::Action(action)
                );
                let repeat = crate::video::native_window::NativeVideoKeyEvent {
                    repeat: true,
                    ..key
                };
                assert_eq!(
                    app.resolve_native_video_key_action(idx, &repeat, false, false),
                    None
                );
                assert_eq!(
                    app.dispatch_native_video_key_event(&ctx, idx, repeat),
                    NativeVideoKeyOutcome::NoMatch
                );
                // No captured normal folder list: the handler reports unavailability,
                // rather than falling back to DFS or changing the playing file.
                assert!(app.folder_nav_pending.is_none());
                assert_eq!(app.fullscreen_idx, Some(idx));
                assert_eq!(player_seek_base(&app, idx), 100.0);
            }
            let rows = app.keymap.command_display_rows_for_active_scopes(
                crate::keymap::FS_VIDEO_ACTIVE_SCOPES,
                false,
            );
            for action in [KeyAction::FsListOrderPrev, KeyAction::FsListOrderNext] {
                let row = rows.iter().find(|row| row.spec.action == action).unwrap();
                assert!(App::native_video_help_includes_row(row));
            }
        }
    }

    #[test]
    fn manual_nav_wrap_does_not_change_native_or_music_seek_targets() {
        for wrap in [false, true] {
            let (mut app, idx) = setup_seek_app();
            app.settings.fullscreen_manual_nav_wrap = wrap;
            app.settings.video_loop_mode = crate::settings::VideoLoopMode::Off;
            let ctx = egui::Context::default();
            for (route, target) in [
                ("native_bar", 5.0),
                ("native_start", 0.0),
                ("native_key", 83.0),
                ("music_bar", 5.0),
                ("music_relative", 117.0),
                ("music_start", 0.0),
            ] {
                reset_seek_player(&mut app, idx);
                match route {
                    "native_bar" => app.handle_native_video_seek_command(&ctx, idx, 5.0),
                    "native_start" => app.handle_native_video_seek_to_start_command(&ctx, idx),
                    "native_key" => {
                        assert!(matches!(
                            app.dispatch_native_video_key_event(
                                &ctx,
                                idx,
                                native_key(0x7c, false, false)
                            ),
                            NativeVideoKeyOutcome::Action(KeyAction::VideoSeekBackMedium)
                        ));
                    }
                    "music_bar" => app.music_seek_to(idx, 5.0),
                    "music_relative" => app.music_seek_relative(idx, 17.0),
                    "music_start" => app.music_seek_start(idx),
                    _ => unreachable!(),
                }
                assert_eq!(
                    player_seek_base(&app, idx),
                    target,
                    "wrap={wrap} route={route}"
                );
                assert_eq!(app.fullscreen_idx, Some(idx));
                assert!(app.media_navigation_pending.is_none());
            }
        }
    }

    #[test]
    fn native_seek_start_window_event_works_without_egui_viewport_focus() {
        let ctx = egui::Context::default();
        let mut input = egui::RawInput {
            focused: false,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .focused = Some(false);
        let _ = ctx.run_pass(input, |_| {}).drop_without_applying_deltas();
        assert_eq!(ctx.input(|input| input.viewport().focused), Some(false));

        for (bindings, virtual_key) in [
            ("[FsVideo]\n", 0x57), // Default W, as in AudioTracks.
            ("[FsVideo]\nVideoSeekStart = F15\n", 0x7E),
        ] {
            let (mut app, idx) = setup_seek_app();
            app.keymap = crate::keymap::Keymap::from_ini_str(bindings);
            let key = native_key(virtual_key, false, false);
            app.handle_native_video_window_event(
                &ctx,
                idx,
                crate::video::native_window::NativeVideoWindowEvent::KeyDown(key),
            );
            assert_eq!(player_seek_base(&app, idx), 0.0);
            assert_eq!(ctx.input(|input| input.viewport().focused), Some(false));

            reset_seek_player(&mut app, idx);
            let repeat = crate::video::native_window::NativeVideoKeyEvent {
                repeat: true,
                ..key
            };
            app.handle_native_video_window_event(
                &ctx,
                idx,
                crate::video::native_window::NativeVideoWindowEvent::KeyDown(repeat),
            );
            assert_eq!(player_seek_base(&app, idx), 100.0);
        }
    }

    #[test]
    fn cvd_sim_native_failure_from_inactive_players_disables_global_state_and_notifies_once() {
        let (mut app, idx) = setup_seek_app();
        let idle_idx = app.items.len();
        let path = app.tmp.path().join("idle.mp4");
        app.items.push(GridItem::Video(path.clone()));
        app.thumbnails.push(ThumbnailState::Pending);
        app.fs_cache.insert(
            idle_idx,
            FsCacheEntry::Video {
                player: Box::new(
                    crate::video::VideoPlayer::stream_ready_disconnected_for_test(path),
                ),
                load_seq: 0,
            },
        );
        // Neither failed renderer is the foreground viewer. Diagnostic drain must not
        // depend on fullscreen_idx, key focus, native events or source epochs.
        app.fullscreen_idx = None;
        let ctx = egui::Context::default();
        app.cvd_sim.enabled = true;
        app.sync_cvd_sim_display(&ctx);
        app.feedback_toasts_for_test.clear();
        for failed in [idx, idle_idx] {
            let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get(&failed) else {
                panic!("test player");
            };
            player.inject_native_display_color_failure_for_test(format!(
                "test resource failure {failed}"
            ));
        }
        app.poll_video(&ctx);
        assert!(!app.cvd_sim.enabled);
        assert!(egui_wgpu::display_color_transform(&ctx).is_none());
        let notices = |app: &App| {
            app.feedback_toasts_for_test
                .iter()
                .filter(|(text, _)| text == "色覚シミュレーションの描画を開始できませんでした")
                .count()
        };
        assert_eq!(notices(&app), 1);
        for failed in [idx, idle_idx] {
            let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get(&failed) else {
                panic!("test player");
            };
            assert!(player.take_native_display_color_failure().is_none());
            player.inject_native_display_color_failure_for_test(
                "another renderer's late failure".to_owned(),
            );
        }
        app.poll_video(&ctx);
        assert_eq!(notices(&app), 1);
    }

    #[test]
    fn cvd_sim_native_keys_resolve_and_dispatch_every_action_without_repeats() {
        let (mut app, idx) = setup_seek_app();
        let ctx = egui::Context::default();
        app.keymap = crate::keymap::Keymap::from_ini_str(
            "[Global]\nViewCvdSimToggle = F13\nViewCvdSimCycle = F14\nViewCvdSimProtan = F15\nViewCvdSimDeutan = F16\nViewCvdSimTritan = F17\nViewCvdSimAchromat = F18\n",
        );
        for (offset, action) in App::CVD_SIM_ACTIONS.into_iter().enumerate() {
            app.cvd_sim.enabled = false;
            let first = native_key(0x7c + offset as u32, false, false);
            assert_eq!(
                app.resolve_native_video_key_action(idx, &first, false, false),
                Some(action)
            );
            assert!(
                matches!(app.dispatch_native_video_key_event(&ctx, idx, first), NativeVideoKeyOutcome::Action(actual) if actual == action)
            );
            assert!(app.cvd_sim.enabled, "{action:?}");
            let kind = app.settings.cvd_sim_kind;
            let mut repeat = first;
            repeat.repeat = true;
            assert_ne!(
                app.resolve_native_video_key_action(idx, &repeat, false, false),
                Some(action)
            );
            assert!(
                !matches!(app.dispatch_native_video_key_event(&ctx, idx, repeat), NativeVideoKeyOutcome::Action(actual) if actual == action)
            );
            assert!(app.cvd_sim.enabled);
            assert_eq!(app.settings.cvd_sim_kind, kind);
        }
    }

    #[test]
    fn rebound_always_on_top_native_key_toggles_once_per_press() {
        let (mut app, idx) = setup_seek_app();
        let ctx = egui::Context::default();
        app.keymap = crate::keymap::Keymap::from_ini_str("[Global]\nToggleAlwaysOnTop = F16\n");
        let first = native_key(0x7f, false, false);
        assert!(matches!(
            app.dispatch_native_video_key_event(&ctx, idx, first),
            NativeVideoKeyOutcome::Action(KeyAction::ToggleAlwaysOnTop)
        ));
        assert!(app.settings.always_on_top);
        let mut repeat = first;
        repeat.repeat = true;
        assert!(!matches!(
            app.dispatch_native_video_key_event(&ctx, idx, repeat),
            NativeVideoKeyOutcome::Action(KeyAction::ToggleAlwaysOnTop)
        ));
        assert!(app.settings.always_on_top);
        assert!(matches!(
            app.dispatch_native_video_key_event(&ctx, idx, first),
            NativeVideoKeyOutcome::Action(KeyAction::ToggleAlwaysOnTop)
        ));
        assert!(!app.settings.always_on_top);
    }

    #[test]
    fn saved_position_clear_native_keys_dispatch_independently_without_repeats() {
        let (mut app, idx) = setup_seek_app();
        let ctx = egui::Context::default();
        app.keymap = crate::keymap::Keymap::from_ini_str(
            "[Global]\nClearVideoMediaMemory = F16\nClearBookResumePositions = F17\n",
        );
        let book = app.tmp.path().join("native-clear.zip");
        app.persist_book_resume(
            book.clone(),
            1,
            crate::book_resume_db::ReadingMeterValue::new(2, 4),
        );
        app.book_resume_writer
            .as_ref()
            .unwrap()
            .read_all()
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        app.settings.video_resume_positions.insert(
            "keep-media".into(),
            crate::settings::VideoResumePosition::Media(42.0),
        );
        let mut repeat = native_key(0x7f, false, false);
        repeat.repeat = true;
        assert!(!matches!(
            app.dispatch_native_video_key_event(&ctx, idx, repeat),
            NativeVideoKeyOutcome::Action(KeyAction::ClearVideoMediaMemory)
        ));
        assert_eq!(
            app.settings
                .video_resume_positions
                .get("keep-media")
                .map(crate::settings::VideoResumePosition::stored_secs),
            Some(&42.0)
        );
        assert!(matches!(
            app.dispatch_native_video_key_event(&ctx, idx, native_key(0x80, false, false)),
            NativeVideoKeyOutcome::Action(KeyAction::ClearBookResumePositions)
        ));
        app.book_resume_writer
            .as_ref()
            .unwrap()
            .read_all()
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        app.poll_book_resume_meters(&ctx);
        assert_eq!(app.book_resume_db.as_ref().unwrap().count(), 0);
        assert_eq!(
            app.settings
                .video_resume_positions
                .get("keep-media")
                .map(crate::settings::VideoResumePosition::stored_secs),
            Some(&42.0)
        );
        // Reading again after clearing remains enabled; media clear must leave it alone.
        app.persist_book_resume(book.clone(), 2, None);
        assert!(matches!(
            app.dispatch_native_video_key_event(&ctx, idx, native_key(0x7f, false, false)),
            NativeVideoKeyOutcome::Action(KeyAction::ClearVideoMediaMemory)
        ));
        app.book_resume_writer
            .as_ref()
            .unwrap()
            .read_all()
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert!(app.settings.video_resume_positions.is_empty());
        assert_eq!(app.book_resume_db.as_ref().unwrap().count(), 1);
    }

    fn native_key(
        virtual_key: u32,
        shift: bool,
        ctrl: bool,
    ) -> crate::video::native_window::NativeVideoKeyEvent {
        crate::video::native_window::NativeVideoKeyEvent {
            receipt: crate::mouse_seek_debug::test_receipt(1),
            virtual_key,
            scan_code: 0,
            extended: matches!(virtual_key, 0x25 | 0x27),
            shift,
            ctrl,
            alt: false,
            repeat: false,
        }
    }

    fn setup_seek_app() -> (crate::app::AppTestEnvForTest, usize) {
        let mut app = crate::app::setup_app_for_test();
        app.settings.video_seek_small_secs = 3;
        app.settings.video_seek_medium_secs = 17;
        app.settings.video_seek_large_secs = 43;
        app.keymap = crate::keymap::Keymap::from_ini_str(
            "[FsVideo]\nVideoSeekBackMedium = F13\nVideoSeekForwardMedium = F14\n",
        );
        let path = std::path::PathBuf::from(r"C:\clips\configurable-seek.mp4");
        let idx = app.items.len();
        app.items.push(GridItem::Video(path.clone()));
        app.thumbnails.push(ThumbnailState::Pending);
        app.rebuild_visible_indices();
        reset_seek_player(&mut app, idx);
        app.fullscreen_idx = Some(idx);
        (app, idx)
    }

    #[test]
    fn paused_seek_handlers_preserve_pause_and_explicit_commands_start() {
        use crate::video::{NativeVideoOutputEvent as Ev, PlaybackStartOrigin};
        for route in [
            "bar",
            "strip",
            "relative",
            "j",
            "k",
            "j-start",
            "w",
            "hud-start",
            "tile",
            "music-bar",
            "music-relative",
            "music-start",
            "music-marker",
        ] {
            let (mut app, idx) = setup_seek_app();
            let ctx = egui::Context::default();
            app.fullscreen_idx = Some(idx);
            let path = app.fs_video_player(idx).unwrap().path().clone();
            if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&idx) {
                player.install_native_ui_probe_for_test();
            }
            {
                let player = app.fs_video_player(idx).unwrap();
                player.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
                player.take_playback_success();
                player.set_playing_with_origin(false, PlaybackStartOrigin::UserPlay);
                player.set_position_for_test(10.0);
            }
            let expected_play = matches!(route, "w" | "hud-start" | "tile" | "music-start");
            match route {
                "bar" => app.handle_native_video_seek_command(&ctx, idx, 12.0),
                "strip" => {
                    let worker = crate::video::seek_strip_wave::SeekStripWaveWorker::spawn(
                        path.clone(),
                        Some(0),
                        Some(0),
                        None,
                    );
                    let mut session = VideoSeekStripSession::for_wave_holdover_test(path, worker);
                    session.owner_fs_idx = idx;
                    session.items_generation = app.items_generation;
                    let stamp = session.render_stamp().at_generation(1);
                    app.video_seek_strip_runtime = VideoSeekStripRuntime::Open(Box::new(session));
                    assert!(app.seek_strip_event_stamp_is_current(idx, stamp, false));
                    app.handle_native_video_output_event(
                        &ctx,
                        idx,
                        0,
                        Ev::CommitSeekStrip {
                            center: crate::video::seek_strip::SeekStripCenter::Waveform {
                                center_time_secs: 12.0,
                            },
                            stamp,
                        },
                    );
                }
                "relative" => {
                    assert!(matches!(
                        app.dispatch_native_video_key_event(
                            &ctx,
                            idx,
                            native_key(0x27, false, false)
                        ),
                        NativeVideoKeyOutcome::FixedAction(
                            NativeVideoFixedKeyAction::SeekForwardMedium
                        )
                    ));
                }
                "j" | "k" => {
                    if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&idx) {
                        player.set_chapters_for_test(&[6.0, 12.0]);
                    }
                    app.jump_native_video_marker(idx, route == "k");
                }
                "j-start" => app.jump_native_video_marker(idx, false),
                "w" => {
                    app.dispatch_native_video_key_event(&ctx, idx, native_key(0x57, false, false));
                }
                "hud-start" => {
                    app.handle_native_video_output_event(&ctx, idx, 0, Ev::SeekToStartAndPlay);
                }
                "tile" => app.handle_native_video_tile_seek_command(&ctx, idx, 12.0),
                "music-bar" => app.music_seek_to(idx, 12.0),
                "music-relative" => app.music_seek_relative(idx, 2.0),
                "music-start" => app.music_seek_start(idx),
                "music-marker" => app.music_marker_jump(idx, false),
                _ => unreachable!(),
            }
            let target = match route {
                "relative" => 27.0,
                "j" => 6.0,
                "j-start" | "w" | "hud-start" | "music-start" | "music-marker" => 0.0,
                _ => 12.0,
            };
            let player = app.fs_video_player(idx).unwrap();
            assert_eq!(player.position(), target, "{route}");
            assert_eq!(player.intent_playing(), expected_play, "{route}");
            assert_eq!(player.current_seek_serial(), 1, "{route}");
            player.complete_seek_for_test(target);
            assert_eq!(player.is_playing(), expected_play, "{route}");
            assert_eq!(
                player.take_playback_success().is_some(),
                expected_play,
                "{route}"
            );
            assert!(
                !app.maybe_start_normalize_scan_for_play_intent(idx) || expected_play,
                "{route}"
            );
        }
    }

    #[test]
    fn paused_seek_music_relative_accumulates_coalesced_targets() {
        let (mut app, idx) = setup_seek_app();
        for expected in [103.0, 106.0, 109.0] {
            app.music_seek_relative(idx, 3.0);
            let player = app.fs_video_player(idx).unwrap();
            assert_eq!(player.user_seek_base_secs_for_test(), expected);
            assert!(!player.intent_playing());
        }
    }

    #[test]
    fn paused_seek_marker_after_relative_uses_pending_and_dsp_requested_position() {
        use crate::video::{PlaybackStartOrigin, SeekOrigin, SeekPlayback};
        for dsp_wait in [false, true] {
            for music in [false, true] {
                let (mut app, idx) = setup_seek_app();
                let ctx = egui::Context::default();
                app.settings.video_seek_medium_secs = 5;
                let path = app.fs_video_player(idx).unwrap().path().clone();
                if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&idx) {
                    player.set_chapters_for_test(&[12.0, 20.0]);
                    if dsp_wait {
                        player.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
                        player.take_playback_success();
                        player.enable_dsp_acquisition_for_test();
                    }
                    player.seek(10.0, SeekPlayback::PreserveIntent, SeekOrigin::User);
                }
                app.dispatch_native_video_key_event(&ctx, idx, native_key(0x27, false, false));
                let player = app.fs_video_player(idx).unwrap();
                assert_eq!(player.position(), 10.0, "precondition: clock lags request");
                assert_eq!(player.user_seek_base_secs(), 15.0);
                assert!(!player.is_playing());
                if music {
                    app.video_audio_mode = Some(idx);
                    app.music_bookmarks_loaded_for = Some(path);
                    app.music_bookmarks = [12.0, 20.0]
                        .into_iter()
                        .enumerate()
                        .map(|(i, pts_secs)| crate::video_bookmarks::VideoBookmarkMeta {
                            id: i as i64 + 1,
                            pts_secs,
                            title: None,
                        })
                        .collect();
                    app.music_marker_jump(idx, true);
                } else {
                    app.jump_native_video_marker(idx, true);
                }
                let player = app.fs_video_player(idx).unwrap();
                assert_eq!(player.user_seek_base_secs(), 20.0, "{dsp_wait}/{music}");
                assert!(!player.is_playing());
                if !dsp_wait {
                    assert!(!player.intent_playing());
                    assert_eq!(player.current_seek_serial(), 1, "target remains coalesced");
                }
            }
        }
    }

    #[test]
    fn paused_seek_marker_requested_position_preserves_epsilon_and_start_tolerance() {
        use crate::video::{SeekOrigin, SeekPlayback};
        for (clock, requested, next, markers, expected) in [
            (10.0, 11.7, true, vec![12.0, 20.0], 20.0),
            (10.0, 20.0, true, vec![12.0, 20.0, 25.0], 25.0),
            (10.0, 12.0, false, vec![6.0, 12.0, 20.0], 6.0),
            (10.0, 0.0, false, vec![6.0, 12.0], 0.0),
            (0.01, 0.2, false, vec![6.0, 12.0], 0.0),
        ] {
            let (mut app, idx) = setup_seek_app();
            let player = match app.fs_cache.get_mut(&idx).unwrap() {
                FsCacheEntry::Video { player, .. } => player,
                _ => unreachable!(),
            };
            player.set_chapters_for_test(&markers);
            player.seek(clock, SeekPlayback::PreserveIntent, SeekOrigin::User);
            player.seek(requested, SeekPlayback::PreserveIntent, SeekOrigin::User);
            assert_eq!(player.position(), clock);
            assert_eq!(player.user_seek_base_secs(), requested);
            app.jump_native_video_marker(idx, next);
            let player = app.fs_video_player(idx).unwrap();
            assert_eq!(
                player.user_seek_base_secs(),
                expected,
                "{clock}/{requested}/{next}"
            );
            assert!(!player.intent_playing());
        }
    }

    #[test]
    fn paused_seek_current_bookmarks_and_loop_selection_use_requested_position() {
        use crate::video::{NativeVideoOutputEvent as Ev, SeekOrigin, SeekPlayback};
        for music in [false, true] {
            let (mut app, idx) = setup_seek_app();
            let ctx = egui::Context::default();
            let path = app.fs_video_player(idx).unwrap().path().clone();
            {
                let player = match app.fs_cache.get_mut(&idx).unwrap() {
                    FsCacheEntry::Video { player, .. } => player,
                    _ => unreachable!(),
                };
                player.set_chapters_for_test(&[0.0, 12.0, 20.0]);
                player.seek(10.0, SeekPlayback::PreserveIntent, SeekOrigin::User);
                player.seek(15.0, SeekPlayback::PreserveIntent, SeekOrigin::User);
            }
            app.settings.video_loop_mode = crate::settings::VideoLoopMode::Chapter;
            if music {
                app.video_audio_mode = Some(idx);
                app.music_bookmarks_loaded_for = Some(path.clone());
                app.music_bookmarks = [0.0, 12.0, 20.0]
                    .into_iter()
                    .enumerate()
                    .map(|(i, pts_secs)| crate::video_bookmarks::VideoBookmarkMeta {
                        id: i as i64 + 1,
                        pts_secs,
                        title: None,
                    })
                    .collect();
                app.settings.video_loop_mode = crate::settings::VideoLoopMode::Bookmark;
                app.apply_music_loop_mode(idx);
            } else {
                app.apply_loop_mode_to_player(idx);
            }
            assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 12.0);
            assert_eq!(
                app.last_loop_pos.get(&idx).unwrap().0,
                10.0,
                "runtime baseline stays on the clock"
            );
            if music {
                app.add_music_bookmark_at_current(idx);
            } else {
                app.handle_native_video_output_event(&ctx, idx, 0, Ev::AddBookmarkCurrent);
            }
            let bookmarks = app
                .video_bookmark_db
                .as_ref()
                .unwrap()
                .list_marker_entries(&path);
            assert!(bookmarks.iter().any(|bookmark| bookmark.pts_secs == 15.0));
            if !music {
                app.handle_native_video_output_event(
                    &ctx,
                    idx,
                    0,
                    Ev::AddBookmarkAt { target_secs: 7.0 },
                );
                let bookmarks = app
                    .video_bookmark_db
                    .as_ref()
                    .unwrap()
                    .list_marker_entries(&path);
                assert!(
                    bookmarks.iter().any(|bookmark| bookmark.pts_secs == 7.0),
                    "explicit position remains explicit"
                );
            }
            assert_eq!(app.fs_video_player(idx).unwrap().position(), 10.0);
            assert!(!app.fs_video_player(idx).unwrap().intent_playing());
        }
    }

    fn reset_seek_player(app: &mut App, idx: usize) {
        let path = std::path::PathBuf::from(r"C:\clips\configurable-seek.mp4");
        let mut player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
        player.set_duration_for_test(300.0);
        player.set_position_for_test(100.0);
        app.fs_cache.insert(
            idx,
            FsCacheEntry::Video {
                player: Box::new(player),
                load_seq: 0,
            },
        );
    }

    #[test]
    fn native_book_preferred_rating_ordinary_video_and_audio_apply_to_item() {
        use super::super::book_materialization::ProjectionRecipe;
        use crate::keymap::{RatingEdit, RatingStepDirection};
        let ctx = egui::Context::default();
        for audio in [false, true] {
            let (mut app, idx) = setup_seek_app();
            if audio {
                app.items[idx] = GridItem::Audio(PathBuf::from(r"C:\clips\rating.mp3"));
            }
            app.projection_recipe = ProjectionRecipe::OrdinaryList;
            app.current_folder = Some(PathBuf::from(r"C:\clips"));
            app.keymap = crate::keymap::Keymap::from_ini_str(
                "[Rating]\nRatingBookPreferredStepUp = F13\nRatingBookPreferredClear = F14\n",
            );
            let item_key = app.rating_path_key(idx).unwrap();
            let container_key = crate::adjustment_db::normalize_path(Path::new(r"C:\clips"));
            let outcome =
                app.dispatch_native_video_key_event(&ctx, idx, native_key(0x7c, false, false));
            assert_eq!(
                outcome,
                NativeVideoKeyOutcome::FixedAction(
                    NativeVideoFixedKeyAction::RatingBookPreferred {
                        applied_to: NativeVideoBookPreferredAppliedTo::Item,
                        edit: RatingEdit::Step(RatingStepDirection::Up),
                    }
                )
            );
            assert_eq!(app.rating_db.as_ref().unwrap().get(&item_key), 4);
            assert_eq!(app.get_rating(idx), 4);
            assert_eq!(app.rating_db.as_ref().unwrap().get(&container_key), 0);
            assert_eq!(app.meta_undo.undo_len(), 1);
            let outcome =
                app.dispatch_native_video_key_event(&ctx, idx, native_key(0x7d, false, false));
            assert_eq!(
                outcome,
                NativeVideoKeyOutcome::FixedAction(
                    NativeVideoFixedKeyAction::RatingBookPreferred {
                        applied_to: NativeVideoBookPreferredAppliedTo::Item,
                        edit: RatingEdit::Assign(0),
                    }
                )
            );
            assert_eq!(app.rating_db.as_ref().unwrap().get(&item_key), 0);
            assert_eq!(app.meta_undo.undo_len(), 2);
        }
    }

    #[test]
    fn native_book_preferred_rating_accepted_book_uses_container_and_preserves_page() {
        use super::super::book_materialization::{BookScope, ProjectionRecipe};
        use crate::keymap::{RatingEdit, RatingStepDirection};
        let (mut app, idx) = setup_seek_app();
        let ctx = egui::Context::default();
        let folder = PathBuf::from(r"C:\clips");
        app.current_folder = Some(folder.clone());
        app.projection_recipe = ProjectionRecipe::Book(BookScope::ImageFolder(folder.clone()));
        app.keymap = crate::keymap::Keymap::from_ini_str(
            "[Rating]\nRatingBookPreferredStepUp = F13\nRatingBookPreferred5 = F14\n",
        );
        let item_key = app.rating_path_key(idx).unwrap();
        let book_key = crate::adjustment_db::normalize_path(&folder);
        let outcome =
            app.dispatch_native_video_key_event(&ctx, idx, native_key(0x7c, false, false));
        assert_eq!(
            outcome,
            NativeVideoKeyOutcome::FixedAction(NativeVideoFixedKeyAction::RatingBookPreferred {
                applied_to: NativeVideoBookPreferredAppliedTo::Book,
                edit: RatingEdit::Step(RatingStepDirection::Up),
            })
        );
        assert_eq!(app.rating_db.as_ref().unwrap().get(&book_key), 4);
        assert_eq!(app.container_rating_stars_for_test(), Some(4));
        assert_eq!(app.rating_db.as_ref().unwrap().get(&item_key), 0);
        assert_eq!(app.get_rating(idx), 0);
        assert_eq!(app.meta_undo.undo_len(), 1);
        let outcome =
            app.dispatch_native_video_key_event(&ctx, idx, native_key(0x7d, false, false));
        assert_eq!(
            outcome,
            NativeVideoKeyOutcome::FixedAction(NativeVideoFixedKeyAction::RatingBookPreferred {
                applied_to: NativeVideoBookPreferredAppliedTo::Book,
                edit: RatingEdit::Assign(5),
            })
        );
        assert_eq!(app.rating_db.as_ref().unwrap().get(&book_key), 5);
        assert_eq!(app.meta_undo.undo_len(), 2);
        app.dispatch_native_video_key_event(&ctx, idx, native_key(0x7c, false, false));
        assert_eq!(app.rating_db.as_ref().unwrap().get(&book_key), 5);
        assert_eq!(app.meta_undo.undo_len(), 2);
        assert_eq!(app.rating_db.as_ref().unwrap().get(&item_key), 0);
    }

    #[test]
    fn native_book_preferred_rating_unavailable_does_not_write_an_item_or_container() {
        use super::super::book_materialization::{BookScope, ProjectionRecipe};
        let (mut app, idx) = setup_seek_app();
        let ctx = egui::Context::default();
        let folder = PathBuf::from(r"C:\clips");
        let other_book = PathBuf::from(r"C:\other-book");
        app.current_folder = Some(folder.clone());
        app.projection_recipe = ProjectionRecipe::Book(BookScope::ImageFolder(other_book.clone()));
        app.keymap = crate::keymap::Keymap::from_ini_str("[Rating]\nRatingBookPreferred5 = F13\n");
        let item_key = app.rating_path_key(idx).unwrap();
        let outcome =
            app.dispatch_native_video_key_event(&ctx, idx, native_key(0x7c, false, false));
        assert_eq!(
            outcome,
            NativeVideoKeyOutcome::FixedAction(NativeVideoFixedKeyAction::RatingBookPreferred {
                applied_to: NativeVideoBookPreferredAppliedTo::Unavailable,
                edit: crate::keymap::RatingEdit::Assign(5),
            })
        );
        for key in [
            item_key,
            crate::adjustment_db::normalize_path(&folder),
            crate::adjustment_db::normalize_path(&other_book),
        ] {
            assert_eq!(app.rating_db.as_ref().unwrap().get(&key), 0);
        }
        assert_eq!(app.meta_undo.undo_len(), 0);
    }

    #[test]
    fn native_collection_shortcut_routes_video_and_audio_once_for_the_live_fs_index() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        app.keymap =
            crate::keymap::Keymap::from_ini_str("[FsVideo]\nVideoAddToCollectionTarget = F13\n");
        app.items = vec![
            GridItem::Video(std::path::PathBuf::from(r"C:\clips\one.mp4")),
            GridItem::Audio(std::path::PathBuf::from(r"C:\clips\two.mp3")),
        ];
        for idx in 0..2 {
            app.fullscreen_idx = Some(idx);
            assert!(matches!(
                app.dispatch_native_video_key_event(&ctx, idx, native_key(0x7C, false, false)),
                NativeVideoKeyOutcome::Action(KeyAction::VideoAddToCollectionTarget)
            ));
            let mut repeat = native_key(0x7C, false, false);
            repeat.repeat = true;
            assert!(!matches!(
                app.dispatch_native_video_key_event(&ctx, idx, repeat),
                NativeVideoKeyOutcome::Action(KeyAction::VideoAddToCollectionTarget)
            ));
        }
        app.fullscreen_idx = Some(1);
        assert!(!matches!(
            app.dispatch_native_video_key_event(&ctx, 0, native_key(0x7C, false, false)),
            NativeVideoKeyOutcome::Action(KeyAction::VideoAddToCollectionTarget)
        ));
    }

    fn player_position(app: &App, idx: usize) -> f64 {
        match app.fs_cache.get(&idx) {
            Some(FsCacheEntry::Video { player, .. }) => player.position(),
            _ => panic!("test video player missing"),
        }
    }

    fn player_volume(app: &App, idx: usize) -> f64 {
        match app.fs_cache.get(&idx) {
            Some(FsCacheEntry::Video { player, .. }) => player.volume(),
            _ => panic!("test video player missing"),
        }
    }

    fn player_seek_base(app: &App, idx: usize) -> f64 {
        match app.fs_cache.get(&idx) {
            Some(FsCacheEntry::Video { player, .. }) => player.user_seek_base_secs_for_test(),
            _ => panic!("test video player missing"),
        }
    }

    fn setup_mouse_hold_app() -> (
        crate::app::AppTestEnvForTest,
        usize,
        u64,
        crate::video::native_window::NativeVideoMouseInputOwner,
    ) {
        let (mut app, idx) = setup_seek_app();
        let player = match app.fs_cache.get_mut(&idx) {
            Some(FsCacheEntry::Video { player, .. }) => player,
            _ => panic!("test video player missing"),
        };
        player.configure_native_timing_for_test(100.0, 300.0, false, false);
        let source_epoch = player.native_source_epoch().expect("native source epoch");
        assert_eq!(
            player.native_committed_generation(),
            Some(0),
            "the disconnected fixture models an initial presenter before any placement commit"
        );
        let owner = crate::video::native_window::NativeVideoMouseInputOwner {
            window_source: crate::video::native_window::NativeVideoWindowSource::Presenter,
            receiver_hwnd: player.native_presenter_hwnd(),
            // The first real presenter window starts at generation 1 while the App-side
            // committed generation is still the stale-close floor 0.
            window_generation: 1,
        };
        assert_ne!(owner.receiver_hwnd, 0);
        (app, idx, source_epoch, owner)
    }

    fn native_extra_mouse_event(
        receipt_id: u64,
        owner: crate::video::native_window::NativeVideoMouseInputOwner,
        button: crate::video::native_window::NativeVideoMouseButton,
        down: bool,
        double_click: bool,
    ) -> crate::video::native_window::NativeVideoMouseButtonEvent {
        crate::video::native_window::NativeVideoMouseButtonEvent {
            receipt: crate::mouse_seek_debug::test_receipt(receipt_id),
            owner,
            button,
            down,
            double_click,
            x: 120,
            y: 80,
            shift: false,
            ctrl: false,
            #[cfg(feature = "test-script")]
            smoke_metadata: None,
        }
    }

    fn route_native_mouse_button(
        app: &mut App,
        ctx: &egui::Context,
        fs_idx: usize,
        source_epoch: u64,
        event: crate::video::native_window::NativeVideoMouseButtonEvent,
    ) {
        app.handle_native_video_output_event(
            ctx,
            fs_idx,
            source_epoch,
            crate::video::NativeVideoOutputEvent::Window(
                crate::video::native_window::NativeVideoWindowEvent::MouseButton(event),
            ),
        );
    }

    fn set_video_mouse_action(
        app: &mut App,
        slot: crate::ring_shortcut::MouseButtonSlot,
        action: crate::ring_shortcut::RingActionId,
    ) {
        let profile = app
            .settings
            .ring_shortcuts
            .mouse_button_profile_mut(crate::ring_shortcut::RingShortcutContext::VideoFullscreen);
        match slot {
            crate::ring_shortcut::MouseButtonSlot::Back => profile.back = action,
            crate::ring_shortcut::MouseButtonSlot::Forward => profile.forward = action,
            crate::ring_shortcut::MouseButtonSlot::Middle => profile.middle = action,
        }
    }

    #[test]
    fn native_mouse_repeat_timing_clamps_and_uses_documented_fallbacks() {
        let slowest = native_mouse_repeat_timing_from_system_values(Some(0), Some(0));
        assert_eq!(slowest.initial_delay, std::time::Duration::from_millis(250));
        assert_eq!(slowest.interval, std::time::Duration::from_millis(400));

        let fastest = native_mouse_repeat_timing_from_system_values(Some(3), Some(31));
        assert_eq!(
            fastest.initial_delay,
            std::time::Duration::from_millis(1000)
        );
        assert_eq!(
            fastest.interval,
            std::time::Duration::from_secs_f64(1.0 / 30.0)
        );
        assert_eq!(
            native_mouse_repeat_timing_from_system_values(Some(99), Some(99)),
            fastest
        );
        assert_eq!(
            native_mouse_repeat_timing_from_system_values(None, None),
            native_mouse_repeat_timing_from_system_values(Some(1), Some(20))
        );
    }

    #[test]
    fn raw_xbutton_hold_generation_uses_the_committed_stale_floor() {
        use crate::ring_shortcut::{MouseButtonSlot, RingActionId};
        use crate::video::native_window::NativeVideoMouseButton;

        let ctx = egui::Context::default();
        let (mut app, idx, source_epoch, owner) = setup_mouse_hold_app();
        set_video_mouse_action(
            &mut app,
            MouseButtonSlot::Back,
            RingActionId::VideoSeekBackSmall,
        );
        assert_eq!(owner.window_generation, 1);
        assert_eq!(app.native_video_committed_generation_for(idx), 0);

        route_native_mouse_button(
            &mut app,
            &ctx,
            idx,
            source_epoch,
            native_extra_mouse_event(90, owner, NativeVideoMouseButton::Extra1, true, false),
        );
        assert!(
            app.native_video_mouse_seek_holds.back.is_some(),
            "the initial generation 1 presenter is current above the committed floor 0"
        );
        app.native_video_mouse_seek_holds.clear();

        app.bump_native_video_committed_generation(idx, 1);
        route_native_mouse_button(
            &mut app,
            &ctx,
            idx,
            source_epoch,
            native_extra_mouse_event(91, owner, NativeVideoMouseButton::Extra1, true, false),
        );
        assert!(
            app.native_video_mouse_seek_holds.back.is_some(),
            "the committed current generation remains valid"
        );
        app.native_video_mouse_seek_holds.clear();

        app.bump_native_video_committed_generation(idx, 2);
        route_native_mouse_button(
            &mut app,
            &ctx,
            idx,
            source_epoch,
            native_extra_mouse_event(92, owner, NativeVideoMouseButton::Extra1, true, false),
        );
        assert!(
            app.native_video_mouse_seek_holds.back.is_none(),
            "an older generation is rejected even if Windows reuses the same HWND"
        );
    }

    #[test]
    fn all_six_video_seek_actions_arm_a_standard_raw_xbutton_hold() {
        use crate::ring_shortcut::{MouseButtonSlot, RingActionId};
        use crate::video::native_window::NativeVideoMouseButton;

        let ctx = egui::Context::default();
        let (mut app, idx, source_epoch, owner) = setup_mouse_hold_app();
        let actions = [
            RingActionId::VideoSeekBackSmall,
            RingActionId::VideoSeekBackMedium,
            RingActionId::VideoSeekBackLarge,
            RingActionId::VideoSeekForwardSmall,
            RingActionId::VideoSeekForwardMedium,
            RingActionId::VideoSeekForwardLarge,
        ];
        for (offset, action) in actions.into_iter().enumerate() {
            set_video_mouse_action(&mut app, MouseButtonSlot::Back, action.clone());
            route_native_mouse_button(
                &mut app,
                &ctx,
                idx,
                source_epoch,
                native_extra_mouse_event(
                    100 + offset as u64,
                    owner,
                    NativeVideoMouseButton::Extra1,
                    true,
                    false,
                ),
            );
            assert_eq!(
                app.native_video_mouse_seek_holds
                    .back
                    .as_ref()
                    .expect("seek action must arm the raw hold")
                    .action,
                action
            );
            assert!(app.native_video_mouse_seek_holds.clear());
        }
    }

    #[test]
    fn raw_xbutton_hold_validates_context_source_assignment_modal_and_parked_owners() {
        use crate::ring_shortcut::{MouseButtonSlot, RingActionId};
        use crate::video::native_window::NativeVideoMouseButton;

        let ctx = egui::Context::default();
        let (mut app, idx, source_epoch, owner) = setup_mouse_hold_app();
        set_video_mouse_action(
            &mut app,
            MouseButtonSlot::Back,
            RingActionId::VideoSeekBackSmall,
        );
        route_native_mouse_button(
            &mut app,
            &ctx,
            idx,
            source_epoch,
            native_extra_mouse_event(120, owner, NativeVideoMouseButton::Extra1, true, false),
        );
        let hold = app
            .native_video_mouse_seek_holds
            .back
            .as_ref()
            .expect("valid raw hold")
            .clone();
        assert!(app.native_video_mouse_seek_hold_valid(&hold));

        let mut wrong_context = hold.clone();
        wrong_context.context_id = ViewerContextId::for_test(hold.context_id.serial() + 1000);
        assert!(!app.native_video_mouse_seek_hold_valid(&wrong_context));

        let mut wrong_fs = hold.clone();
        wrong_fs.fs_idx += 1;
        assert!(!app.native_video_mouse_seek_hold_valid(&wrong_fs));

        let mut wrong_epoch = hold.clone();
        wrong_epoch.source_epoch += 1;
        assert!(!app.native_video_mouse_seek_hold_valid(&wrong_epoch));

        set_video_mouse_action(&mut app, MouseButtonSlot::Back, RingActionId::VideoMute);
        assert!(!app.native_video_mouse_seek_hold_valid(&hold));
        set_video_mouse_action(
            &mut app,
            MouseButtonSlot::Back,
            RingActionId::VideoSeekBackSmall,
        );

        if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get(&idx) {
            player.set_native_overlay_input_routing_for_test(
                crate::video::native_presenter::NativeOverlayInputRouting {
                    modal_dialog_active: true,
                    ..Default::default()
                },
            );
        }
        assert!(!app.native_video_mouse_seek_hold_valid(&hold));
        if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get(&idx) {
            player.set_native_overlay_input_routing_for_test(Default::default());
        }

        app.native_video_parked_live_input_window_id = Some(77);
        assert!(!app.native_video_mouse_seek_hold_valid(&hold));
    }

    #[test]
    fn raw_xbutton_hold_is_immediate_bounded_and_stops_on_lossless_up() {
        use crate::ring_shortcut::{MouseButtonSlot, RingActionId};
        use crate::video::native_window::NativeVideoMouseButton;

        let ctx = egui::Context::default();
        let (mut app, idx, source_epoch, owner) = setup_mouse_hold_app();
        set_video_mouse_action(
            &mut app,
            MouseButtonSlot::Back,
            RingActionId::VideoSeekBackSmall,
        );

        route_native_mouse_button(
            &mut app,
            &ctx,
            idx,
            source_epoch,
            native_extra_mouse_event(10, owner, NativeVideoMouseButton::Extra1, true, false),
        );
        assert_eq!(
            player_seek_base(&app, idx),
            97.0,
            "DOWN executes immediately once"
        );
        let first_due = app
            .native_video_mouse_seek_holds
            .back
            .as_ref()
            .expect("back hold armed")
            .next_repeat_at;
        let before_due = first_due - std::time::Duration::from_millis(1);
        assert!(
            app.tick_native_video_mouse_seek_holds(&ctx, before_due)
                .is_some()
        );
        assert_eq!(player_seek_base(&app, idx), 97.0);

        assert!(
            app.tick_native_video_mouse_seek_holds(&ctx, first_due)
                .is_some()
        );
        assert_eq!(player_seek_base(&app, idx), 94.0);
        let hold = app
            .native_video_mouse_seek_holds
            .back
            .as_ref()
            .expect("hold remains armed after repeat");
        let late = hold.next_repeat_at + hold.repeat_interval * 8;
        assert!(app.tick_native_video_mouse_seek_holds(&ctx, late).is_some());
        assert_eq!(
            player_seek_base(&app, idx),
            91.0,
            "an overdue frame performs one repeat without catch-up burst"
        );
        assert!(
            app.native_video_mouse_seek_holds
                .back
                .as_ref()
                .expect("hold rescheduled")
                .next_repeat_at
                > late
        );

        route_native_mouse_button(
            &mut app,
            &ctx,
            idx,
            source_epoch,
            native_extra_mouse_event(11, owner, NativeVideoMouseButton::Extra1, false, false),
        );
        assert!(app.native_video_mouse_seek_holds.back.is_none());
        assert!(
            app.tick_native_video_mouse_seek_holds(&ctx, late + std::time::Duration::from_secs(1))
                .is_none()
        );
        assert_eq!(player_seek_base(&app, idx), 91.0);
    }

    #[test]
    fn raw_xbutton_double_click_and_two_buttons_keep_independent_press_counts() {
        use crate::ring_shortcut::{MouseButtonSlot, RingActionId};
        use crate::video::native_window::NativeVideoMouseButton;

        let ctx = egui::Context::default();
        let (mut app, idx, source_epoch, owner) = setup_mouse_hold_app();
        set_video_mouse_action(
            &mut app,
            MouseButtonSlot::Back,
            RingActionId::VideoSeekBackSmall,
        );
        for event in [
            native_extra_mouse_event(20, owner, NativeVideoMouseButton::Extra1, true, false),
            native_extra_mouse_event(21, owner, NativeVideoMouseButton::Extra1, false, false),
            native_extra_mouse_event(22, owner, NativeVideoMouseButton::Extra1, true, true),
            native_extra_mouse_event(23, owner, NativeVideoMouseButton::Extra1, false, false),
        ] {
            route_native_mouse_button(&mut app, &ctx, idx, source_epoch, event);
        }
        assert_eq!(player_seek_base(&app, idx), 94.0);
        assert!(app.native_video_mouse_seek_holds.back.is_none());
        drop(app);

        let (mut app, idx, source_epoch, owner) = setup_mouse_hold_app();
        set_video_mouse_action(
            &mut app,
            MouseButtonSlot::Back,
            RingActionId::VideoSeekBackSmall,
        );
        set_video_mouse_action(
            &mut app,
            MouseButtonSlot::Forward,
            RingActionId::VideoSeekForwardLarge,
        );
        route_native_mouse_button(
            &mut app,
            &ctx,
            idx,
            source_epoch,
            native_extra_mouse_event(24, owner, NativeVideoMouseButton::Extra1, true, false),
        );
        route_native_mouse_button(
            &mut app,
            &ctx,
            idx,
            source_epoch,
            native_extra_mouse_event(25, owner, NativeVideoMouseButton::Extra2, true, false),
        );
        assert_eq!(player_seek_base(&app, idx), 140.0);
        let due = app
            .native_video_mouse_seek_holds
            .back
            .as_ref()
            .unwrap()
            .next_repeat_at
            .max(
                app.native_video_mouse_seek_holds
                    .forward
                    .as_ref()
                    .unwrap()
                    .next_repeat_at,
            );
        let _ = app.tick_native_video_mouse_seek_holds(&ctx, due);
        assert_eq!(player_seek_base(&app, idx), 180.0);

        route_native_mouse_button(
            &mut app,
            &ctx,
            idx,
            source_epoch,
            native_extra_mouse_event(26, owner, NativeVideoMouseButton::Extra1, false, false),
        );
        assert!(app.native_video_mouse_seek_holds.back.is_none());
        let forward_due = app
            .native_video_mouse_seek_holds
            .forward
            .as_ref()
            .expect("forward hold survives back release")
            .next_repeat_at;
        let _ = app.tick_native_video_mouse_seek_holds(&ctx, forward_due);
        assert_eq!(player_seek_base(&app, idx), 223.0);
        route_native_mouse_button(
            &mut app,
            &ctx,
            idx,
            source_epoch,
            native_extra_mouse_event(27, owner, NativeVideoMouseButton::Extra2, false, false),
        );
        assert!(app.native_video_mouse_seek_holds.forward.is_none());
    }

    #[test]
    fn raw_xbutton_hold_arms_only_seek_and_revalidates_owner_boundaries() {
        use crate::ring_shortcut::{MouseButtonSlot, RingActionId};
        use crate::video::native_window::NativeVideoMouseButton;

        let ctx = egui::Context::default();
        let (mut app, idx, source_epoch, owner) = setup_mouse_hold_app();
        set_video_mouse_action(&mut app, MouseButtonSlot::Back, RingActionId::VideoMute);
        route_native_mouse_button(
            &mut app,
            &ctx,
            idx,
            source_epoch,
            native_extra_mouse_event(30, owner, NativeVideoMouseButton::Extra1, true, false),
        );
        assert!(
            app.video_session_muted,
            "non-seek action still executes once"
        );
        assert!(app.native_video_mouse_seek_holds.back.is_none());

        set_video_mouse_action(
            &mut app,
            MouseButtonSlot::Back,
            RingActionId::VideoSeekBackSmall,
        );
        route_native_mouse_button(
            &mut app,
            &ctx,
            idx,
            source_epoch,
            native_extra_mouse_event(31, owner, NativeVideoMouseButton::Extra1, true, false),
        );
        assert!(app.native_video_mouse_seek_holds.back.is_some());
        let wrong_owner = crate::video::native_window::NativeVideoMouseInputOwner {
            receiver_hwnd: owner.receiver_hwnd + 1,
            ..owner
        };
        route_native_mouse_button(
            &mut app,
            &ctx,
            idx,
            source_epoch,
            native_extra_mouse_event(
                32,
                wrong_owner,
                NativeVideoMouseButton::Extra1,
                false,
                false,
            ),
        );
        assert!(
            app.native_video_mouse_seek_holds.back.is_some(),
            "a sibling HWND release cannot terminate this owner"
        );

        let due = app
            .native_video_mouse_seek_holds
            .back
            .as_ref()
            .unwrap()
            .next_repeat_at;
        if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get(&idx) {
            player.bump_native_committed_generation(owner.window_generation + 1);
        }
        let position = player_position(&app, idx);
        assert!(app.tick_native_video_mouse_seek_holds(&ctx, due).is_none());
        assert_eq!(player_position(&app, idx), position);
        assert!(app.native_video_mouse_seek_holds.back.is_none());
        drop(app);

        let (mut audio_app, audio_idx, audio_epoch, audio_owner) = setup_mouse_hold_app();
        set_video_mouse_action(
            &mut audio_app,
            MouseButtonSlot::Back,
            RingActionId::VideoSeekBackSmall,
        );
        audio_app.video_audio_mode = Some(audio_idx);
        route_native_mouse_button(
            &mut audio_app,
            &ctx,
            audio_idx,
            audio_epoch,
            native_extra_mouse_event(33, audio_owner, NativeVideoMouseButton::Extra1, true, false),
        );
        assert!(audio_app.native_video_mouse_seek_holds.back.is_none());
    }

    #[test]
    fn native_video_keys_apply_all_configured_steps_and_plain_medium() {
        let ctx = egui::Context::default();
        let cases = [
            (
                native_key(0x25, true, false),
                97.0,
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekBackSmall),
            ),
            (
                native_key(0x27, true, false),
                103.0,
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekForwardSmall),
            ),
            (
                native_key(0x7C, false, false),
                83.0,
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekBackMedium),
            ),
            (
                native_key(0x7D, false, false),
                117.0,
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekForwardMedium),
            ),
            (
                native_key(0x25, false, true),
                57.0,
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekBackLarge),
            ),
            (
                native_key(0x27, false, true),
                143.0,
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekForwardLarge),
            ),
            (
                native_key(0x25, false, false),
                83.0,
                NativeVideoKeyOutcome::FixedAction(NativeVideoFixedKeyAction::SeekBackMedium),
            ),
            (
                native_key(0x27, false, false),
                117.0,
                NativeVideoKeyOutcome::FixedAction(NativeVideoFixedKeyAction::SeekForwardMedium),
            ),
        ];

        for (key, expected_position, expected_outcome) in cases {
            let (mut app, idx) = setup_seek_app();
            let outcome = app.dispatch_native_video_key_event(&ctx, idx, key);
            assert_eq!(outcome, expected_outcome);
            assert_eq!(player_position(&app, idx), expected_position);
        }
    }

    #[test]
    fn tile_mode_keeps_arrow_keys_out_of_seek() {
        let ctx = egui::Context::default();
        let (mut app, idx) = setup_seek_app();
        app.video_tile_mode_active = true;

        let outcome =
            app.dispatch_native_video_key_event(&ctx, idx, native_key(0x27, false, false));

        assert_eq!(
            outcome,
            NativeVideoKeyOutcome::FixedAction(NativeVideoFixedKeyAction::TileCursorNext)
        );
        assert_eq!(player_position(&app, idx), 100.0);
    }

    #[test]
    fn ring_and_touch_stage_resolve_in_the_current_app_context() {
        let ctx = egui::Context::default();

        let (mut app, idx) = setup_seek_app();
        let _ = app.apply_ring_action(
            &ctx,
            crate::ring_shortcut::RingShortcutContext::VideoFullscreen,
            crate::ring_shortcut::RingActionId::VideoSeekForwardSmall,
            "test",
        );
        assert_eq!(player_position(&app, idx), 103.0);

        reset_seek_player(&mut app, idx);
        app.video_audio_mode = Some(idx);
        let _ = app.apply_ring_action(
            &ctx,
            crate::ring_shortcut::RingShortcutContext::VideoFullscreen,
            crate::ring_shortcut::RingActionId::VideoSeekBackLarge,
            "test",
        );
        assert_eq!(player_position(&app, idx), 57.0);

        reset_seek_player(&mut app, idx);
        app.video_audio_mode = None;
        let source_epoch = match app.fs_cache.get(&idx) {
            Some(FsCacheEntry::Video { player, .. }) => player.native_source_epoch().unwrap(),
            _ => unreachable!(),
        };
        app.handle_native_video_output_event(
            &ctx,
            idx,
            source_epoch.wrapping_add(1),
            crate::video::NativeVideoOutputEvent::SeekMedium { forward: true },
        );
        assert_eq!(player_position(&app, idx), 100.0);

        app.settings.video_seek_medium_secs = 19;
        app.handle_native_video_output_event(
            &ctx,
            idx,
            source_epoch,
            crate::video::NativeVideoOutputEvent::SeekMedium { forward: true },
        );
        assert_eq!(player_position(&app, idx), 119.0);
    }

    #[test]
    fn physical_mouse_buttons_execute_configured_video_seek_and_keep_other_routes() {
        use crate::ring_shortcut::{MouseButtonSlot, RingActionId, RingShortcutContext};

        let ctx = egui::Context::default();
        let (mut app, idx) = setup_seek_app();
        for (slot, action, ring_position) in [
            (
                MouseButtonSlot::Back,
                RingActionId::VideoSeekBackSmall,
                97.0,
            ),
            (
                MouseButtonSlot::Forward,
                RingActionId::VideoSeekForwardSmall,
                103.0,
            ),
            (
                MouseButtonSlot::Middle,
                RingActionId::VideoSeekBackMedium,
                83.0,
            ),
            (
                MouseButtonSlot::Back,
                RingActionId::VideoSeekForwardMedium,
                117.0,
            ),
            (
                MouseButtonSlot::Forward,
                RingActionId::VideoSeekBackLarge,
                57.0,
            ),
            (
                MouseButtonSlot::Middle,
                RingActionId::VideoSeekForwardLarge,
                143.0,
            ),
        ] {
            let profile = app
                .settings
                .ring_shortcuts
                .mouse_button_profile_mut(RingShortcutContext::VideoFullscreen);
            match slot {
                MouseButtonSlot::Back => profile.back = action.clone(),
                MouseButtonSlot::Forward => profile.forward = action.clone(),
                MouseButtonSlot::Middle => profile.middle = action.clone(),
            }
            reset_seek_player(&mut app, idx);

            let result = app.dispatch_mouse_button(
                &ctx,
                slot,
                crate::app::ActionSurface::Viewer,
                "video-mouse-seek-test",
            );

            assert!(result.navigation.is_none());
            assert_eq!(result.dispatched_action.as_ref(), Some(&action));
            assert_eq!(
                player_position(&app, idx),
                ring_position,
                "physical {slot:?} must execute configured {} exactly once",
                action.as_str()
            );

            reset_seek_player(&mut app, idx);
            let _ = app.apply_ring_action(
                &ctx,
                RingShortcutContext::VideoFullscreen,
                action,
                "video-ring-seek-test",
            );
            assert_eq!(
                player_position(&app, idx),
                ring_position,
                "the same action remains available outside physical mouse buttons"
            );
        }

        app.video_session_muted = false;
        app.settings
            .ring_shortcuts
            .mouse_button_profile_mut(RingShortcutContext::VideoFullscreen)
            .middle = RingActionId::VideoMute;
        let _ = app.apply_mouse_button(
            &ctx,
            MouseButtonSlot::Middle,
            crate::app::ActionSurface::Viewer,
            "active-video-mouse-action-test",
        );
        assert!(
            app.video_session_muted,
            "non-seek video mouse-button actions must remain active"
        );
    }

    #[test]
    fn native_normal_wheel_resolves_current_settings_and_preserves_epoch_ownership() {
        let ctx = egui::Context::default();
        let (mut app, idx) = setup_seek_app();
        let source_epoch = match app.fs_cache.get(&idx) {
            Some(FsCacheEntry::Video { player, .. }) => player.native_source_epoch().unwrap(),
            _ => unreachable!(),
        };
        let stale_epoch = source_epoch.wrapping_add(1);

        app.settings.ring_shortcuts.video_normal_wheel_action =
            crate::ring_shortcut::VideoNormalWheelActionId::AdjustVolume;
        app.settings.video_volume = 1.0;
        if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get(&idx) {
            player.set_volume(1.0);
        }
        let expected_down = crate::settings::step_video_volume_by_fader_key_step(1.0, -1);
        app.handle_native_video_output_event(
            &ctx,
            idx,
            source_epoch,
            crate::video::NativeVideoOutputEvent::NormalWheel { delta: -120 },
        );
        assert_eq!(player_volume(&app, idx), expected_down);
        assert_eq!(app.settings.video_volume, expected_down);

        app.handle_native_video_output_event(
            &ctx,
            idx,
            stale_epoch,
            crate::video::NativeVideoOutputEvent::NormalWheel { delta: -120 },
        );
        assert_eq!(player_volume(&app, idx), expected_down);
        assert_eq!(app.settings.video_volume, expected_down);

        app.settings.ring_shortcuts.video_normal_wheel_action =
            crate::ring_shortcut::VideoNormalWheelActionId::NavigateItems;
        let now = std::time::Instant::now();
        app.native_video_fast_swap_pending = Some(NativeVideoFastSwapPending {
            target_idx: idx,
            target_path: std::path::PathBuf::from(r"C:\clips\configurable-seek.mp4"),
            source_epoch,
            started_at: now,
            deadline: now + std::time::Duration::from_secs(2),
            parked_live_window_id: None,
        });
        app.handle_native_video_output_event(
            &ctx,
            idx,
            stale_epoch,
            crate::video::NativeVideoOutputEvent::NormalWheel { delta: 120 },
        );
        assert_eq!(app.native_video_deferred_nav_delta, Some(-1));
        assert_eq!(player_volume(&app, idx), expected_down);

        app.native_video_deferred_nav_delta = None;
        app.handle_native_video_output_event(
            &ctx,
            idx + 1,
            source_epoch,
            crate::video::NativeVideoOutputEvent::NormalWheel { delta: 120 },
        );
        assert!(app.native_video_deferred_nav_delta.is_none());
        assert_eq!(player_volume(&app, idx), expected_down);
        assert_eq!(app.settings.video_volume, expected_down);

        app.settings.ring_shortcuts.video_normal_wheel_action =
            crate::ring_shortcut::VideoNormalWheelActionId::AdjustVolume;
        let expected_up = crate::settings::step_video_volume_by_fader_key_step(expected_down, 1);
        app.handle_native_video_output_event(
            &ctx,
            idx,
            source_epoch,
            crate::video::NativeVideoOutputEvent::NormalWheel { delta: 120 },
        );
        assert_eq!(player_volume(&app, idx), expected_up);
        assert_eq!(app.settings.video_volume, expected_up);
        assert!(app.native_video_deferred_nav_delta.is_none());
    }
}

#[cfg(all(test, windows))]
mod native_video_key_observation_tests {
    use super::*;

    fn strip_player_with_audio_for_test(path: std::path::PathBuf) -> crate::video::VideoPlayer {
        let mut player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
        player.set_opened_audio_stream_for_test(0, 0);
        player
    }

    fn diagnostic_record(
        seq: u64,
        repeat: bool,
        outcome: NativeVideoKeyOutcome,
    ) -> NativeVideoKeyDiagnosticRecord {
        NativeVideoKeyDiagnosticRecord {
            seq,
            fs_idx: 7,
            presentation: ViewerPresentation::DetachedWindow,
            video_audio_mode: Some(7),
            music_vst_shell: true,
            foreground_hwnd: 0xA1,
            presenter_hwnd: 0xB2,
            key: crate::video::native_window::NativeVideoKeyEvent {
                receipt: crate::mouse_seek_debug::test_receipt(1),
                virtual_key: 0x5A,
                scan_code: 0x2C,
                extended: true,
                shift: false,
                ctrl: true,
                alt: true,
                repeat,
            },
            outcome,
        }
    }

    #[test]
    fn native_video_key_diagnostic_format_contains_every_observation_field() {
        let line = format_native_video_key_diagnostic(&diagnostic_record(
            42,
            false,
            NativeVideoKeyOutcome::Action(KeyAction::VideoToggleAudioMode),
        ));
        assert_eq!(
            line,
            "[native-video-key] seq=42 virtual_key=0x5A scan_code=0x002C extended=true ctrl=true shift=false alt=true repeat=false fs_idx=7 presentation=detached video_audio_mode=Some(7) music_vst_shell=true foreground_hwnd=0xA1 presenter_hwnd=0xB2 outcome=action:VideoToggleAudioMode"
        );
    }

    #[test]
    fn native_video_key_outcome_format_is_typed_and_complete() {
        let cases = [
            (
                NativeVideoKeyOutcome::Blocked(NativeVideoKeyBlockReason::MusicVstShell),
                "blocked:music_vst_shell",
            ),
            (
                NativeVideoKeyOutcome::Blocked(NativeVideoKeyBlockReason::NormalizeModal),
                "blocked:normalize_modal",
            ),
            (
                NativeVideoKeyOutcome::Action(KeyAction::VideoPin),
                "action:VideoPin",
            ),
            (
                NativeVideoKeyOutcome::FixedAction(NativeVideoFixedKeyAction::RatingContainer(5)),
                "action:rating_container_5",
            ),
            (
                NativeVideoKeyOutcome::FixedAction(
                    NativeVideoFixedKeyAction::RatingBookPreferred {
                        applied_to: NativeVideoBookPreferredAppliedTo::Book,
                        edit: crate::keymap::RatingEdit::Assign(4),
                    },
                ),
                "action:rating_book_preferred_book_Assign(4)",
            ),
            (
                NativeVideoKeyOutcome::FixedAction(
                    NativeVideoFixedKeyAction::RatingBookPreferred {
                        applied_to: NativeVideoBookPreferredAppliedTo::Item,
                        edit: crate::keymap::RatingEdit::Step(
                            crate::keymap::RatingStepDirection::Up,
                        ),
                    },
                ),
                "action:rating_book_preferred_item_Step(Up)",
            ),
            (
                NativeVideoKeyOutcome::FixedAction(
                    NativeVideoFixedKeyAction::RatingBookPreferred {
                        applied_to: NativeVideoBookPreferredAppliedTo::Unavailable,
                        edit: crate::keymap::RatingEdit::Assign(5),
                    },
                ),
                "action:rating_book_preferred_unavailable_Assign(5)",
            ),
            (NativeVideoKeyOutcome::NoMatch, "no_match"),
        ];
        for (outcome, expected) in cases {
            assert_eq!(outcome.format(), expected);
        }
    }

    #[test]
    fn native_video_repeat_batch_counts_every_event_and_outcome() {
        let mut batch = NativeVideoKeyRepeatBatch::new(diagnostic_record(
            10,
            true,
            NativeVideoKeyOutcome::Action(KeyAction::VideoSeekBackSmall),
        ));
        batch.observe(diagnostic_record(
            11,
            true,
            NativeVideoKeyOutcome::Action(KeyAction::VideoSeekBackSmall),
        ));
        batch.observe(diagnostic_record(12, true, NativeVideoKeyOutcome::NoMatch));

        let line = format_native_video_key_repeat_batch(&batch);
        assert_eq!(batch.count, 3);
        assert!(line.contains("repeat_batch count=3 seq_first=10 seq_last=12"));
        assert!(line.contains("outcomes=[action:VideoSeekBackSmall=2,no_match=1]"));
        assert!(line.contains("first=(seq=10 virtual_key=0x5A"));
        assert!(line.contains("last=(seq=12 virtual_key=0x5A"));
    }

    #[test]
    fn video_audio_enter_gate_covers_all_six_early_return_reasons() {
        let transition_reason = VideoAudioEnterRejectReason::TransitionInProgress {
            mode_switch: false,
            source_swap: true,
            detached_host_switch: false,
        };
        let reject_cases = [
            (
                VideoAudioEnterGate::AlreadyActive(true),
                VideoAudioEnterRejectReason::AlreadyActive,
            ),
            (
                VideoAudioEnterGate::ItemOrFullscreen {
                    is_video: true,
                    fullscreen_matches: false,
                },
                VideoAudioEnterRejectReason::ItemOrFullscreenMismatch,
            ),
            (
                VideoAudioEnterGate::Transition {
                    mode_switch: false,
                    source_swap: true,
                    detached_host_switch: false,
                },
                transition_reason,
            ),
            (
                VideoAudioEnterGate::PresenterAvailable(false),
                VideoAudioEnterRejectReason::PresenterUnavailable,
            ),
            (
                VideoAudioEnterGate::AudioTrackMissing(true),
                VideoAudioEnterRejectReason::NoAudioTrack,
            ),
            (
                VideoAudioEnterGate::DetachedEntryTarget {
                    detached: true,
                    target_available: false,
                },
                VideoAudioEnterRejectReason::DetachedEntryTargetUnavailable,
            ),
        ];
        assert_eq!(reject_cases.len(), 6);
        for (gate, expected) in reject_cases {
            assert_eq!(video_audio_enter_gate_rejection(gate), Some(expected));
        }

        let allowed_cases = [
            VideoAudioEnterGate::AlreadyActive(false),
            VideoAudioEnterGate::ItemOrFullscreen {
                is_video: true,
                fullscreen_matches: true,
            },
            VideoAudioEnterGate::Transition {
                mode_switch: false,
                source_swap: false,
                detached_host_switch: false,
            },
            VideoAudioEnterGate::PresenterAvailable(true),
            VideoAudioEnterGate::AudioTrackMissing(false),
            VideoAudioEnterGate::DetachedEntryTarget {
                detached: false,
                target_available: false,
            },
        ];
        for gate in allowed_cases {
            assert_eq!(video_audio_enter_gate_rejection(gate), None);
        }
    }

    #[test]
    fn video_audio_enter_result_format_includes_source_and_typed_reason() {
        let cases = [
            (
                VideoAudioEnterSource::NativeKey,
                VideoAudioEnterOutcome::Rejected(VideoAudioEnterRejectReason::AlreadyActive),
                "[video-audio] enter result source=native_key fs_idx=9 outcome=rejected:already_active",
            ),
            (
                VideoAudioEnterSource::NativeOutputEvent,
                VideoAudioEnterOutcome::Rejected(
                    VideoAudioEnterRejectReason::ItemOrFullscreenMismatch,
                ),
                "[video-audio] enter result source=native_output_event fs_idx=9 outcome=rejected:item_or_fullscreen_mismatch",
            ),
            (
                VideoAudioEnterSource::DeferredCompletion,
                VideoAudioEnterOutcome::Rejected(
                    VideoAudioEnterRejectReason::TransitionInProgress {
                        mode_switch: true,
                        source_swap: false,
                        detached_host_switch: false,
                    },
                ),
                "[video-audio] enter result source=deferred_completion fs_idx=9 outcome=rejected:transition_in_progress(mode_switch=true,source_swap=false,detached_host_switch=false)",
            ),
            (
                VideoAudioEnterSource::NativeKey,
                VideoAudioEnterOutcome::Rejected(VideoAudioEnterRejectReason::PresenterUnavailable),
                "[video-audio] enter result source=native_key fs_idx=9 outcome=rejected:presenter_unavailable",
            ),
            (
                VideoAudioEnterSource::NativeOutputEvent,
                VideoAudioEnterOutcome::Rejected(VideoAudioEnterRejectReason::NoAudioTrack),
                "[video-audio] enter result source=native_output_event fs_idx=9 outcome=rejected:no_audio_track",
            ),
            (
                VideoAudioEnterSource::DeferredCompletion,
                VideoAudioEnterOutcome::Rejected(
                    VideoAudioEnterRejectReason::DetachedEntryTargetUnavailable,
                ),
                "[video-audio] enter result source=deferred_completion fs_idx=9 outcome=rejected:detached_entry_target_unavailable",
            ),
        ];
        assert_eq!(cases.len(), 6);
        for (source, outcome, expected) in cases {
            assert_eq!(
                format_video_audio_enter_result(source, 9, outcome),
                expected
            );
        }
        assert_eq!(
            format_video_audio_enter_result(
                VideoAudioEnterSource::NativeKey,
                9,
                VideoAudioEnterOutcome::Entered,
            ),
            "[video-audio] enter result source=native_key fs_idx=9 outcome=entered"
        );
    }

    /// 見えていないモードは背景で全尺を解析しない (R-21)。
    ///
    /// 波形 worker は要求が無くても粗い全尺解析を進める。モードを切り替えても止めて
    /// いなかったので、不可視のまま再生とサムネイル生成の I/O・CPU を奪い続けていた。
    /// サムネイル側は要求駆動で、要求が止まれば自分で寝る (両方の worker loop を読んで
    /// 確認した) ので、対になる述語は無い。
    #[test]
    fn only_the_visible_waveform_keeps_analysing_in_the_background() {
        assert!(!wave_background_paused_for_mode(
            crate::settings::VideoSeekStripMode::Waveform
        ));
        assert!(wave_background_paused_for_mode(
            crate::settings::VideoSeekStripMode::Thumbnails
        ));
    }

    /// 開いているセッションを畳むとき、同じ動画なら波形ワーカーを預ける。
    ///
    /// **`cancel` を呼んではいけない。** cancel は不可逆でスレッドがそこで終わるので、
    /// 預けたつもりの死んだワーカーを次のセッションが拾い、全尺解析が二度と進まなくなる。
    /// 同一性で「そのまま預かった」ことまで確かめる。
    #[test]
    fn folding_a_session_hands_the_wave_worker_over_instead_of_killing_it() {
        for (cause, handed_over) in [
            (crate::video::seek_strip::SeekStripCloseCause::Toggle, true),
            (
                crate::video::seek_strip::SeekStripCloseCause::FullscreenExit,
                false,
            ),
            (
                crate::video::seek_strip::SeekStripCloseCause::VideoChanged,
                false,
            ),
        ] {
            let mut app = crate::app::tests::phase_c_support::setup_app();
            let dir = tempfile::tempdir().expect("tempdir");
            let path = dir.path().join("clip.mp4");
            let worker = crate::video::seek_strip_wave::SeekStripWaveWorker::spawn(
                path.clone(),
                Some(0),
                Some(0),
                None,
            );
            let identity = worker.identity_for_test();
            app.video_seek_strip_runtime = VideoSeekStripRuntime::Open(Box::new(
                VideoSeekStripSession::for_wave_holdover_test(path, worker),
            ));

            app.stop_video_seek_strip_session(cause);

            let held = app.video_seek_strip_wave_holdover.as_ref();
            assert_eq!(held.is_some(), handed_over, "{cause:?} のあとの持ち越し");
            if let Some(held) = held {
                assert_eq!(
                    held.worker.identity_for_test(),
                    identity,
                    "{cause:?} で別のワーカーを預けている"
                );
                assert!(
                    held.worker.background_is_paused(),
                    "{cause:?} で預けたのに背景の全尺解析が止まっていない"
                );
                assert!(
                    !held.worker.is_cancelled_for_test(),
                    "{cause:?} で預けた worker を止めている (拾っても解析が進まない)"
                );
            }
        }
    }

    /// 持ち越したワーカーは、同じ動画のときだけ**そのまま**戻る。
    ///
    /// 戻ってくるのが同じワーカーであること自体が要件なので、同一性で確かめる。
    /// 別の動画なら新しく作り、預かっていた方は落として止める。
    ///
    /// 拾った側で背景段が止まったままだと、「速いはずの 2 回目」が永遠に埋まらない。
    /// 預けるときに止めるので、拾うときに戻すのは対で必要。
    #[test]
    fn the_held_wave_worker_comes_back_only_for_the_same_video() {
        let dir = tempfile::tempdir().expect("tempdir");
        let one = dir.path().join("one.mp4");
        let other = dir.path().join("other.mp4");

        let worker = crate::video::seek_strip_wave::SeekStripWaveWorker::spawn(
            one.clone(),
            Some(0),
            Some(0),
            None,
        );
        let held_identity = worker.identity_for_test();
        // 預けるときと同じ状態にしてから拾わせる。
        worker.set_background_paused(true);
        let mut holdover = Some(HeldSeekStripWaveWorker {
            owner_fs_idx: 0,
            path: one.clone(),
            audio_stream_index: Some(0),
            source_epoch: 7,
            items_generation: 11,
            worker,
        });

        let reused = take_or_spawn_seek_strip_wave_worker(
            &mut holdover,
            0,
            &one,
            Some(0),
            Some(0),
            7,
            11,
            None,
        );
        assert_eq!(
            reused.identity_for_test(),
            held_identity,
            "同じ動画なのに作り直している"
        );
        assert!(
            !reused.background_is_paused(),
            "拾った側で背景の全尺解析が止まったままになっている"
        );
        assert!(holdover.is_none(), "持ち越しは 1 本ぶんだけ");

        let worker = crate::video::seek_strip_wave::SeekStripWaveWorker::spawn(
            one.clone(),
            Some(0),
            Some(0),
            None,
        );
        let stale_identity = worker.identity_for_test();
        let mut holdover = Some(HeldSeekStripWaveWorker {
            owner_fs_idx: 0,
            path: one.clone(),
            audio_stream_index: Some(0),
            source_epoch: 7,
            items_generation: 11,
            worker,
        });
        let fresh = take_or_spawn_seek_strip_wave_worker(
            &mut holdover,
            0,
            &other,
            Some(0),
            Some(0),
            7,
            11,
            None,
        );
        assert_ne!(
            fresh.identity_for_test(),
            stale_identity,
            "別の動画に前のワーカーを使い回している"
        );
        assert!(holdover.is_none(), "別の動画のものを抱えたままになっている");

        let worker = crate::video::seek_strip_wave::SeekStripWaveWorker::spawn(
            one.clone(),
            Some(0),
            Some(0),
            None,
        );
        let stale_epoch_identity = worker.identity_for_test();
        let mut holdover = Some(HeldSeekStripWaveWorker {
            owner_fs_idx: 0,
            path: one.clone(),
            audio_stream_index: Some(0),
            source_epoch: 7,
            items_generation: 11,
            worker,
        });
        let fresh_epoch = take_or_spawn_seek_strip_wave_worker(
            &mut holdover,
            0,
            &one,
            Some(0),
            Some(0),
            8,
            11,
            None,
        );
        assert_ne!(
            fresh_epoch.identity_for_test(),
            stale_epoch_identity,
            "同じ path でも新しい source epoch に旧 worker を再利用している"
        );

        let worker = crate::video::seek_strip_wave::SeekStripWaveWorker::spawn(
            one.clone(),
            Some(0),
            Some(0),
            None,
        );
        let old_track_worker = worker.identity_for_test();
        let mut holdover = Some(HeldSeekStripWaveWorker {
            owner_fs_idx: 0,
            path: one.clone(),
            audio_stream_index: Some(0),
            source_epoch: 7,
            items_generation: 11,
            worker,
        });
        let other_track = take_or_spawn_seek_strip_wave_worker(
            &mut holdover,
            0,
            &one,
            Some(2),
            Some(0),
            7,
            11,
            None,
        );
        assert_ne!(other_track.identity_for_test(), old_track_worker);
        assert!(holdover.is_none());
    }

    #[test]
    fn closed_runtime_drops_a_held_worker_when_the_source_identity_changes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("clip.mp4");
        let mut app = crate::app::tests::phase_c_support::setup_app();
        let generation = app.items_generation;
        app.video_seek_strip_runtime = VideoSeekStripRuntime::Closed;
        app.video_seek_strip_wave_holdover = Some(HeldSeekStripWaveWorker {
            owner_fs_idx: 0,
            path: path.clone(),
            audio_stream_index: Some(0),
            source_epoch: 7,
            items_generation: generation,
            worker: crate::video::seek_strip_wave::SeekStripWaveWorker::spawn(
                path.clone(),
                Some(0),
                Some(0),
                None,
            ),
        });

        assert!(held_seek_strip_wave_worker_matches_current(
            app.video_seek_strip_wave_holdover.as_ref().unwrap(),
            0,
            Some(&path),
            Some(0),
            Some(7),
            generation,
        ));
        assert!(!held_seek_strip_wave_worker_matches_current(
            app.video_seek_strip_wave_holdover.as_ref().unwrap(),
            0,
            Some(&path),
            Some(0),
            Some(8),
            generation,
        ));

        // The production sync calls this before inspecting whether a strip session is open.
        app.discard_stale_video_seek_strip_wave_holdover(0, Some(&path), Some(0), Some(7));
        assert!(
            app.video_seek_strip_wave_holdover.is_some(),
            "the exact source keeps the reusable worker"
        );
        app.discard_stale_video_seek_strip_wave_holdover(0, Some(&path), Some(0), Some(8));
        assert!(app.video_seek_strip_wave_holdover.is_none());
    }

    #[test]
    fn exact_snapshot_remap_moves_open_and_closed_strip_resources_without_cross_owner_reuse() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("clip.mp4");
        let mut app = crate::app::tests::phase_c_support::setup_app();
        app.items_generation = 12;
        let load_seq = app.input_seq;
        app.fs_cache.insert(
            4,
            crate::fs_animation::FsCacheEntry::Video {
                player: Box::new(strip_player_with_audio_for_test(path.clone())),
                load_seq,
            },
        );
        let worker = crate::video::seek_strip_wave::SeekStripWaveWorker::spawn(
            path.clone(),
            Some(0),
            Some(0),
            None,
        );
        let worker_id = worker.identity_for_test();
        let mut session = VideoSeekStripSession::for_wave_holdover_test(path.clone(), worker);
        session.owner_fs_idx = 2;
        session.items_generation = 11;
        session.source_epoch = 0;
        app.video_seek_strip_runtime = VideoSeekStripRuntime::Open(Box::new(session));

        app.remap_video_seek_strip_for_snapshot(
            &std::collections::HashMap::from([(2, 4)]),
            Some(&path),
        );
        let VideoSeekStripRuntime::Open(session) = &app.video_seek_strip_runtime else {
            panic!("the exact snapshot survivor lost its strip session");
        };
        assert_eq!(session.owner_fs_idx, 4);
        assert_eq!(session.items_generation, 12);
        assert_eq!(
            session.wave_worker.as_ref().unwrap().identity_for_test(),
            worker_id
        );

        let held_worker = crate::video::seek_strip_wave::SeekStripWaveWorker::spawn(
            path.clone(),
            Some(0),
            Some(0),
            None,
        );
        let held_id = held_worker.identity_for_test();
        app.video_seek_strip_runtime = VideoSeekStripRuntime::Closed;
        app.video_seek_strip_wave_holdover = Some(HeldSeekStripWaveWorker {
            owner_fs_idx: 2,
            path: path.clone(),
            audio_stream_index: Some(0),
            source_epoch: 0,
            items_generation: 11,
            worker: held_worker,
        });
        app.remap_video_seek_strip_for_snapshot(
            &std::collections::HashMap::from([(2, 4)]),
            Some(&path),
        );
        let held = app.video_seek_strip_wave_holdover.as_ref().unwrap();
        assert_eq!(held.owner_fs_idx, 4);
        assert_eq!(held.items_generation, 12);
        assert_eq!(held.worker.identity_for_test(), held_id);

        app.video_seek_strip_wave_holdover
            .as_mut()
            .unwrap()
            .owner_fs_idx = 8;
        app.remap_video_seek_strip_for_snapshot(
            &std::collections::HashMap::from([(2, 4)]),
            Some(&path),
        );
        assert!(
            app.video_seek_strip_wave_holdover.is_none(),
            "a sibling or missing SnapshotKey is terminal"
        );
    }

    #[test]
    fn unavailable_source_swap_output_preserves_the_open_strip_resource() {
        let dir = tempfile::tempdir().expect("tempdir");
        let from_path = dir.path().join("from.mp4");
        let target_path = dir.path().join("target.mp4");
        let mut app = crate::app::tests::phase_c_support::setup_app();
        app.items.extend([
            crate::app::GridItem::Video(from_path.clone()),
            crate::app::GridItem::Video(target_path),
        ]);
        app.thumbnails.extend([
            crate::app::ThumbnailState::Pending,
            crate::app::ThumbnailState::Pending,
        ]);
        app.rebuild_visible_indices();
        app.fullscreen_idx = Some(0);
        let load_seq = app.input_seq;
        app.fs_cache.insert(
            0,
            crate::fs_animation::FsCacheEntry::Video {
                player: Box::new(
                    crate::video::VideoPlayer::stream_ready_disconnected_for_test(
                        from_path.clone(),
                    ),
                ),
                load_seq,
            },
        );
        let detached_output = match app.fs_cache.get_mut(&0) {
            Some(crate::fs_animation::FsCacheEntry::Video { player, .. }) => player
                .take_native_output()
                .expect("fixture starts with an owned native output"),
            _ => unreachable!(),
        };
        let worker = crate::video::seek_strip_wave::SeekStripWaveWorker::spawn(
            from_path.clone(),
            Some(0),
            Some(0),
            None,
        );
        let worker_id = worker.identity_for_test();
        let mut session = VideoSeekStripSession::for_wave_holdover_test(from_path, worker);
        session.items_generation = app.items_generation;
        session.source_epoch = 0;
        app.video_seek_strip_runtime = VideoSeekStripRuntime::Open(Box::new(session));

        let ctx = egui::Context::default();
        assert!(
            !app.defer_native_video_source_swap_until_decoder_free(
                &ctx,
                1,
                None,
                false,
                false,
                "test-unavailable",
                crate::app::HistoryTrigger::UserChosen,
            ),
            "a swap that cannot take the source output must not begin"
        );
        let VideoSeekStripRuntime::Open(session) = &app.video_seek_strip_runtime else {
            panic!("failed swap must preserve the open strip session");
        };
        assert_eq!(
            session
                .wave_worker
                .as_ref()
                .map(|worker| worker.identity_for_test()),
            Some(worker_id)
        );
        assert!(
            session
                .wave_worker
                .as_ref()
                .is_some_and(|worker| !worker.is_cancelled_for_test())
        );
        assert!(app.video_seek_strip_wave_holdover.is_none());
        assert!(app.native_video_source_swap_pending.is_none());
        drop(detached_output);
    }

    #[test]
    fn deferred_source_swap_retires_the_old_strip_only_after_output_is_available() {
        let dir = tempfile::tempdir().expect("tempdir");
        let from_path = dir.path().join("from.mp4");
        let target_path = dir.path().join("target.mp4");
        let mut app = crate::app::tests::phase_c_support::setup_app();
        app.items.extend([
            crate::app::GridItem::Video(from_path.clone()),
            crate::app::GridItem::Video(target_path),
        ]);
        app.thumbnails.extend([
            crate::app::ThumbnailState::Pending,
            crate::app::ThumbnailState::Pending,
        ]);
        app.rebuild_visible_indices();
        app.fullscreen_idx = Some(0);
        let load_seq = app.input_seq;
        app.fs_cache.insert(
            0,
            crate::fs_animation::FsCacheEntry::Video {
                player: Box::new(
                    crate::video::VideoPlayer::stream_ready_disconnected_for_test(
                        from_path.clone(),
                    ),
                ),
                load_seq,
            },
        );
        let worker = crate::video::seek_strip_wave::SeekStripWaveWorker::spawn(
            from_path.clone(),
            Some(0),
            Some(0),
            None,
        );
        let mut session = VideoSeekStripSession::for_wave_holdover_test(from_path, worker);
        session.items_generation = app.items_generation;
        session.source_epoch = 0;
        let old_event_stamp = session.render_stamp().at_generation(1);
        app.video_seek_strip_runtime = VideoSeekStripRuntime::Open(Box::new(session));

        let ctx = egui::Context::default();
        assert!(app.defer_native_video_source_swap_until_decoder_free(
            &ctx,
            1,
            None,
            false,
            false,
            "test",
            crate::app::HistoryTrigger::UserChosen,
        ));
        assert!(matches!(
            app.video_seek_strip_runtime,
            VideoSeekStripRuntime::Closed
        ));
        assert!(app.video_seek_strip_wave_holdover.is_none());
        assert!(app.native_video_source_swap_pending.is_some());
        assert!(
            !app.seek_strip_event_stamp_is_current(0, old_event_stamp, true),
            "late RequestWindow from the terminal source must be rejected"
        );
        assert!(
            !app.seek_strip_session_stamp_is_current(
                0,
                crate::video::seek_strip::SeekStripSessionEventStamp {
                    session_id: old_event_stamp.session_id,
                    generation: 1,
                },
                true,
            ),
            "late Visible from the terminal source must be rejected"
        );

        // Updating an already pending replacement cannot recreate an old-source strip.
        assert!(app.defer_native_video_source_swap_until_decoder_free(
            &ctx,
            1,
            None,
            false,
            false,
            "test-update",
            crate::app::HistoryTrigger::UserChosen,
        ));
        assert!(matches!(
            app.video_seek_strip_runtime,
            VideoSeekStripRuntime::Closed
        ));

        // Model deferred completion with a fresh player/resource session. The successor accepts
        // its own first layout but cannot be confused with the old session even when a test
        // output uses the same synthetic source epoch.
        app.native_video_source_swap_pending = None;
        let target_path = match app.items[1].clone() {
            crate::app::GridItem::Video(path) => path,
            _ => unreachable!(),
        };
        let load_seq = app.input_seq;
        app.fs_cache.insert(
            1,
            crate::fs_animation::FsCacheEntry::Video {
                player: Box::new(
                    crate::video::VideoPlayer::stream_ready_disconnected_for_test(
                        target_path.clone(),
                    ),
                ),
                load_seq,
            },
        );
        app.fullscreen_idx = Some(1);
        let worker = crate::video::seek_strip_wave::SeekStripWaveWorker::spawn(
            target_path.clone(),
            Some(0),
            Some(0),
            None,
        );
        let mut successor = VideoSeekStripSession::for_wave_holdover_test(target_path, worker);
        successor.session_id = crate::video::seek_strip::SeekStripSessionId(2);
        successor.owner_fs_idx = 1;
        successor.items_generation = app.items_generation;
        successor.source_epoch = 0;
        successor.presentation = VideoSeekStripPresentationState::AwaitingFirstPresent;
        let successor_stamp = successor.render_stamp().at_generation(1);
        app.video_seek_strip_runtime = VideoSeekStripRuntime::Open(Box::new(successor));
        assert!(app.seek_strip_event_stamp_is_current(1, successor_stamp, false));
        assert!(!app.seek_strip_event_stamp_is_current(1, old_event_stamp, false));
    }

    #[test]
    fn layout_revision_does_not_change_visible_or_suspended_activity() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("clip.mp4");
        let worker = crate::video::seek_strip_wave::SeekStripWaveWorker::spawn(
            path.clone(),
            Some(0),
            Some(0),
            None,
        );
        let mut session = VideoSeekStripSession::for_wave_holdover_test(path, worker);

        assert_eq!(
            session.presentation,
            VideoSeekStripPresentationState::Visible
        );
        session.advance_layout_revision();
        assert_eq!(
            session.layout_revision,
            crate::video::seek_strip::SeekStripLayoutRevision(2)
        );
        assert_eq!(
            session.presentation,
            VideoSeekStripPresentationState::Visible
        );

        session.presentation = VideoSeekStripPresentationState::Suspended;
        session.advance_layout_revision();
        assert_eq!(
            session.layout_revision,
            crate::video::seek_strip::SeekStripLayoutRevision(3)
        );
        assert_eq!(
            session.presentation,
            VideoSeekStripPresentationState::Suspended
        );
        assert!(
            session
                .wave_worker
                .as_ref()
                .is_some_and(|worker| !worker.is_cancelled_for_test()),
            "canonical layout changes keep the resource worker"
        );
    }

    #[test]
    fn hidden_presentation_retains_the_resource_and_first_layout_then_resumes_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("clip.mp4");
        let mut app = crate::app::tests::phase_c_support::setup_app();
        app.items.push(crate::app::GridItem::Video(path.clone()));
        app.thumbnails.push(crate::app::ThumbnailState::Pending);
        app.rebuild_visible_indices();
        app.fullscreen_idx = Some(0);
        let load_seq = app.input_seq;
        app.fs_cache.insert(
            0,
            crate::fs_animation::FsCacheEntry::Video {
                player: Box::new(strip_player_with_audio_for_test(path.clone())),
                load_seq,
            },
        );
        app.settings.video_seek_strip_state = crate::settings::VideoSeekStripState::Waveform;
        app.settings.video_seek_strip_span = crate::video::seek_strip_layout::SeekStripSpan::Window;
        let worker = crate::video::seek_strip_wave::SeekStripWaveWorker::spawn(
            path.clone(),
            Some(0),
            Some(0),
            None,
        );
        let worker_id = worker.identity_for_test();
        let mut session = VideoSeekStripSession::for_wave_holdover_test(path, worker);
        session.items_generation = app.items_generation;
        session.visible_count = 17;
        session.axis = VideoSeekStripAxisState::Ready(std::sync::Arc::new(
            crate::video::seek_strip::StripAxis::whole(session.duration_secs, 17)
                .expect("seeded visible axis"),
        ));
        let first_render_stamp = session.render_stamp();
        let first_event_stamp = first_render_stamp.at_generation(1);
        let presentation_stamp = first_render_stamp.session_at_generation(1);
        app.video_seek_strip_runtime = VideoSeekStripRuntime::Open(Box::new(session));
        let ctx = egui::Context::default();

        // Start from an already-presented waveform resource whose thumbnail worker has never been
        // needed. Hiding the HUD retains that exact resource and canonical 17-cell geometry without
        // spawning the missing worker.
        app.handle_native_video_output_event(
            &ctx,
            0,
            0,
            crate::video::NativeVideoOutputEvent::SeekStripPresentation(
                crate::video::seek_strip::SeekStripPresentationEvent::Hidden(presentation_stamp),
            ),
        );

        let VideoSeekStripRuntime::Open(session) = &app.video_seek_strip_runtime else {
            panic!("HUD hiding must not close the resource session");
        };
        assert_eq!(session.session_id, first_render_stamp.session_id);
        assert_eq!(session.visible_count, 17);
        assert_eq!(
            session
                .wave_worker
                .as_ref()
                .map(|worker| worker.identity_for_test()),
            Some(worker_id)
        );
        assert!(
            session
                .wave_worker
                .as_ref()
                .is_some_and(|worker| worker.background_is_paused())
        );
        assert_eq!(
            app.settings.video_seek_strip_state,
            crate::settings::VideoSeekStripState::Waveform
        );

        assert!(app.set_video_seek_strip_view(
            0,
            crate::video::seek_strip_layout::SeekStripView::showing(
                crate::settings::VideoSeekStripMode::Thumbnails,
                crate::video::seek_strip_layout::SeekStripSpan::Whole,
            ),
        ));
        let VideoSeekStripRuntime::Open(session) = &app.video_seek_strip_runtime else {
            unreachable!();
        };
        assert_eq!(
            session.presentation,
            VideoSeekStripPresentationState::Suspended
        );
        assert!(session.thumbnail_worker.is_none());
        assert_eq!(
            session
                .wave_worker
                .as_ref()
                .map(|worker| worker.identity_for_test()),
            Some(worker_id)
        );
        assert!(matches!(
            &session.axis,
            VideoSeekStripAxisState::Ready(axis) if axis.cell_count() == 17
        ));

        // Presentation visibility is session-scoped, so the old-layout payload may reveal the
        // same resource after canonical settings advanced its revision while hidden.
        app.handle_native_video_output_event(
            &ctx,
            0,
            0,
            crate::video::NativeVideoOutputEvent::SeekStripPresentation(
                crate::video::seek_strip::SeekStripPresentationEvent::Visible {
                    stamp: presentation_stamp,
                    window: Some(crate::video::seek_strip::SeekStripWindowEvent {
                        center: crate::video::seek_strip::SeekStripCenter::Waveform {
                            center_time_secs: 0.0,
                        },
                        visible_count: 99,
                        pixel_width: 9_900,
                        pixel_height: 999,
                        stamp: first_event_stamp,
                    }),
                },
            ),
        );
        let VideoSeekStripRuntime::Open(session) = &app.video_seek_strip_runtime else {
            unreachable!();
        };
        assert_eq!(session.session_id, first_render_stamp.session_id);
        assert_eq!(
            session.presentation,
            VideoSeekStripPresentationState::Visible
        );
        assert!(session.thumbnail_worker.is_some());
        assert_eq!(session.visible_count, 17);
        assert_eq!(
            session
                .wave_worker
                .as_ref()
                .map(|worker| worker.identity_for_test()),
            Some(worker_id)
        );
        assert!(matches!(
            &session.axis,
            VideoSeekStripAxisState::Ready(axis) if axis.cell_count() == 17
        ));

        // The lifecycle stamp deliberately ignores layout revisions, but the embedded geometry
        // does not. A current-layout present repairs the skipped stale geometry without reopening
        // the session or replacing either worker.
        let current_render_stamp = session.render_stamp();
        let current_presentation_stamp = current_render_stamp.session_at_generation(1);
        app.handle_native_video_output_event(
            &ctx,
            0,
            0,
            crate::video::NativeVideoOutputEvent::SeekStripPresentation(
                crate::video::seek_strip::SeekStripPresentationEvent::Visible {
                    stamp: current_presentation_stamp,
                    window: Some(crate::video::seek_strip::SeekStripWindowEvent {
                        center: crate::video::seek_strip::SeekStripCenter::Thumbnails {
                            center_index: 8.5,
                        },
                        visible_count: 19,
                        pixel_width: 1_900,
                        pixel_height: 100,
                        stamp: current_render_stamp.at_generation(1),
                    }),
                },
            ),
        );
        let VideoSeekStripRuntime::Open(session) = &app.video_seek_strip_runtime else {
            unreachable!();
        };
        assert_eq!(session.session_id, first_render_stamp.session_id);
        assert_eq!(session.visible_count, 19);
        assert_eq!(
            session
                .wave_worker
                .as_ref()
                .map(|worker| worker.identity_for_test()),
            Some(worker_id)
        );
        assert!(matches!(
            &session.axis,
            VideoSeekStripAxisState::Ready(axis) if axis.cell_count() == 19
        ));
    }

    #[test]
    fn suspended_whole_strip_applies_compound_visible_geometry_before_requesting_again() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("whole.mp4");
        let mut app = crate::app::tests::phase_c_support::setup_app();
        app.items.push(crate::app::GridItem::Video(path.clone()));
        app.thumbnails.push(crate::app::ThumbnailState::Pending);
        app.rebuild_visible_indices();
        app.fullscreen_idx = Some(0);
        app.settings.video_seek_strip_state = crate::settings::VideoSeekStripState::Thumbnails;
        app.settings.video_seek_strip_span = crate::video::seek_strip_layout::SeekStripSpan::Whole;
        let load_seq = app.input_seq;
        app.fs_cache.insert(
            0,
            crate::fs_animation::FsCacheEntry::Video {
                player: Box::new(strip_player_with_audio_for_test(path.clone())),
                load_seq,
            },
        );

        let disposable_wave = crate::video::seek_strip_wave::SeekStripWaveWorker::spawn(
            path.clone(),
            Some(0),
            Some(0),
            None,
        );
        let mut session =
            VideoSeekStripSession::for_wave_holdover_test(path.clone(), disposable_wave);
        session.wave_worker = None;
        session.items_generation = app.items_generation;
        session.span = crate::video::seek_strip_layout::SeekStripSpan::Whole;
        session.center =
            crate::video::seek_strip::SeekStripCenter::Thumbnails { center_index: 4.5 };
        session.axis = VideoSeekStripAxisState::Ready(std::sync::Arc::new(
            crate::video::seek_strip::StripAxis::whole(session.duration_secs, 9)
                .expect("nine-cell fallback axis"),
        ));
        session.thumbnail_worker = Some(
            crate::video::seek_strip_thumbs::SeekStripThumbnailWorker::spawn(
                path,
                false,
                None,
                session.duration_secs,
                session.min_interval_secs,
                crate::ui_video_tile::pick_interval(session.duration_secs, 240),
            ),
        );
        App::request_video_seek_strip_window(
            &mut session,
            StripThumbnailRequestTrigger::WindowRecalculated,
        );
        assert_eq!(session.last_sent_thumbnail_request_id, Some(1));
        session.presentation = VideoSeekStripPresentationState::Suspended;
        let render_stamp = session.render_stamp();
        let presentation_stamp = render_stamp.session_at_generation(1);
        app.video_seek_strip_runtime = VideoSeekStripRuntime::Open(Box::new(session));

        let wrong_session = crate::video::seek_strip::SeekStripSessionEventStamp {
            session_id: crate::video::seek_strip::SeekStripSessionId(
                presentation_stamp.session_id.0 + 1,
            ),
            generation: presentation_stamp.generation,
        };
        app.handle_native_video_output_event(
            &egui::Context::default(),
            0,
            0,
            crate::video::NativeVideoOutputEvent::SeekStripPresentation(
                crate::video::seek_strip::SeekStripPresentationEvent::Visible {
                    stamp: wrong_session,
                    window: None,
                },
            ),
        );
        assert!(matches!(
            &app.video_seek_strip_runtime,
            VideoSeekStripRuntime::Open(session)
                if session.presentation == VideoSeekStripPresentationState::Suspended
                    && session.visible_count == 9
                    && session.last_sent_thumbnail_request_id == Some(1)
        ));

        app.handle_native_video_output_event(
            &egui::Context::default(),
            0,
            0,
            crate::video::NativeVideoOutputEvent::SeekStripPresentation(
                crate::video::seek_strip::SeekStripPresentationEvent::Visible {
                    stamp: presentation_stamp,
                    window: Some(crate::video::seek_strip::SeekStripWindowEvent {
                        center: crate::video::seek_strip::SeekStripCenter::Thumbnails {
                            center_index: 4.5,
                        },
                        visible_count: 17,
                        pixel_width: 1_700,
                        pixel_height: 100,
                        stamp: render_stamp.at_generation(1),
                    }),
                },
            ),
        );

        let VideoSeekStripRuntime::Open(session) = &app.video_seek_strip_runtime else {
            panic!("compound Visible must keep the resource session open");
        };
        assert_eq!(
            session.presentation,
            VideoSeekStripPresentationState::Visible
        );
        assert_eq!(session.visible_count, 17);
        assert!(matches!(
            &session.axis,
            VideoSeekStripAxisState::Ready(axis) if axis.cell_count() == 17
        ));
        assert!(matches!(
            session.center,
            crate::video::seek_strip::SeekStripCenter::Thumbnails { center_index }
                if center_index.to_bits() == 8.5f64.to_bits()
        ));
        assert_eq!(session.last_sent_thumbnail_request_id, Some(2));
        #[cfg(feature = "test-script")]
        {
            let diagnostic = app.video_seek_strip_runtime.test_script_snapshot();
            assert_eq!(diagnostic.state, "visible");
            assert_eq!(diagnostic.session_id, Some(presentation_stamp.session_id.0));
            assert_eq!(diagnostic.source_epoch, Some(0));
            assert_eq!(diagnostic.receipt_source_epoch, Some(0));
            assert_eq!(
                diagnostic.receipt_session_id,
                Some(presentation_stamp.session_id.0)
            );
            assert_eq!(diagnostic.receipt_generation, Some(1));
            assert_eq!(
                diagnostic.receipt_layout_revision,
                Some(render_stamp.layout_revision.0)
            );
            assert_eq!(diagnostic.receipt_reported_count, Some(17));
            assert!(diagnostic.receipt_visible);
            assert!(diagnostic.receipt_window_applied);
            assert_eq!(diagnostic.visible_count, Some(17));
            assert_eq!(diagnostic.axis_cell_count, Some(17));
            assert_eq!(diagnostic.last_sent_request_id, Some(2));
            assert!(diagnostic.worker_instance_id.is_some_and(|id| id != 0));
        }
    }

    #[test]
    fn native_config_events_require_the_current_layout_or_an_exact_closed_generation() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("clip.mp4");
        let mut app = crate::app::tests::phase_c_support::setup_app();
        app.items.push(crate::app::GridItem::Video(path.clone()));
        app.thumbnails.push(crate::app::ThumbnailState::Pending);
        app.rebuild_visible_indices();
        let fs_idx = 0;
        app.fullscreen_idx = Some(fs_idx);
        let load_seq = app.input_seq;
        app.fs_cache.insert(
            fs_idx,
            crate::fs_animation::FsCacheEntry::Video {
                player: Box::new(strip_player_with_audio_for_test(path.clone())),
                load_seq,
            },
        );
        let worker = crate::video::seek_strip_wave::SeekStripWaveWorker::spawn(
            path.clone(),
            Some(0),
            Some(0),
            None,
        );
        let mut session = VideoSeekStripSession::for_wave_holdover_test(path, worker);
        session.owner_fs_idx = fs_idx;
        session.items_generation = app.items_generation;
        session.source_epoch = 0;
        let old = session.render_stamp().at_generation(1);
        app.video_seek_strip_runtime = VideoSeekStripRuntime::Open(Box::new(session));

        assert!(app.seek_strip_expected_session_is_current(fs_idx, 1, Some(old)));
        let VideoSeekStripRuntime::Open(session) = &mut app.video_seek_strip_runtime else {
            unreachable!();
        };
        session.advance_layout_revision();
        let current = session.render_stamp().at_generation(1);
        assert!(
            !app.seek_strip_expected_session_is_current(fs_idx, 1, Some(old)),
            "a menu/config command from the old native layout cannot overwrite canonical App settings"
        );
        assert!(app.seek_strip_expected_session_is_current(fs_idx, 1, Some(current)));
        assert!(
            !app.seek_strip_event_stamp_is_current(fs_idx, old, false),
            "a range step from the old native layout cannot modify the new mode/range"
        );
        assert!(app.seek_strip_event_stamp_is_current(fs_idx, current, false));

        let VideoSeekStripRuntime::Open(session) = &mut app.video_seek_strip_runtime else {
            unreachable!();
        };
        session.presentation = VideoSeekStripPresentationState::Suspended;
        assert!(
            !app.seek_strip_expected_session_is_current(fs_idx, 1, Some(current)),
            "hidden native chrome cannot mutate canonical settings"
        );

        app.video_seek_strip_runtime = VideoSeekStripRuntime::Closed;
        assert!(app.seek_strip_expected_session_is_current(fs_idx, 1, None));
        assert!(!app.seek_strip_expected_session_is_current(fs_idx, 2, None));
        assert!(!app.seek_strip_expected_session_is_current(fs_idx, 1, Some(current)));
    }

    #[test]
    fn same_native_batch_applies_every_range_step_after_one_exact_layout_check() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("clip.mp4");
        let mut app = crate::app::tests::phase_c_support::setup_app();
        app.items.push(crate::app::GridItem::Video(path.clone()));
        app.thumbnails.push(crate::app::ThumbnailState::Pending);
        app.rebuild_visible_indices();
        let fs_idx = 0;
        app.fullscreen_idx = Some(fs_idx);
        let load_seq = app.input_seq;
        app.fs_cache.insert(
            fs_idx,
            crate::fs_animation::FsCacheEntry::Video {
                player: Box::new(strip_player_with_audio_for_test(path.clone())),
                load_seq,
            },
        );
        app.settings.video_seek_strip_state = crate::settings::VideoSeekStripState::Waveform;
        app.settings.video_seek_strip_span = crate::video::seek_strip_layout::SeekStripSpan::Window;
        app.settings.video_seek_strip_waveform_span_secs = 30.0;
        let worker = crate::video::seek_strip_wave::SeekStripWaveWorker::spawn(
            path.clone(),
            Some(0),
            Some(0),
            None,
        );
        let mut session = VideoSeekStripSession::for_wave_holdover_test(path, worker);
        session.owner_fs_idx = fs_idx;
        session.items_generation = app.items_generation;
        session.source_epoch = 0;
        session.waveform_span_secs = 30.0;
        let initial_revision = session.layout_revision;
        let stamp = session.render_stamp().at_generation(1);
        app.video_seek_strip_runtime = VideoSeekStripRuntime::Open(Box::new(session));

        let steps = vec![
            crate::video::seek_strip::SeekStripRangeStep::Narrower,
            crate::video::seek_strip::SeekStripRangeStep::Narrower,
        ];
        let expected = steps.iter().copied().fold(30.0, |value, step| {
            crate::video::seek_strip::step_seek_strip_range(
                crate::settings::VideoSeekStripMode::Waveform,
                value,
                step,
            )
            .unwrap_or(value)
        });
        let ctx = egui::Context::default();
        app.handle_native_video_output_event(
            &ctx,
            fs_idx,
            0,
            crate::video::NativeVideoOutputEvent::StepSeekStripRange {
                steps: steps.clone(),
                stamp,
            },
        );
        assert_eq!(
            app.settings.video_seek_strip_waveform_span_secs.to_bits(),
            expected.to_bits(),
            "both ordered wheel edges must be applied"
        );
        let VideoSeekStripRuntime::Open(session) = &app.video_seek_strip_runtime else {
            panic!("session closed");
        };
        assert_eq!(session.layout_revision.0, initial_revision.0 + 1);

        app.handle_native_video_output_event(
            &ctx,
            fs_idx,
            0,
            crate::video::NativeVideoOutputEvent::StepSeekStripRange { steps, stamp },
        );
        assert_eq!(
            app.settings.video_seek_strip_waveform_span_secs.to_bits(),
            expected.to_bits(),
            "the old-layout batch must not be replayed after revision advance"
        );
    }

    /// 一時停止は worker loop が読むのと**同じ場所**へ書く。
    ///
    /// 破棄ではなく一時停止なのは、長い動画の粗い解析が高価で、戻ってきたときに作り
    /// 直させないため。実際に coarse chunk を飛ばす所は実メディアが要るので自動テストは
    /// 無く、loop の 2 行の gate は読んで確認している。
    #[test]
    fn pausing_the_background_analysis_is_visible_where_the_worker_reads_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        // 開けないパスでよい。ここで確かめたいのは旗の所在であって解析結果ではない。
        let worker = crate::video::seek_strip_wave::SeekStripWaveWorker::spawn(
            dir.path().join("none.mp4"),
            Some(0),
            Some(0),
            None,
        );
        assert!(!worker.background_is_paused(), "作った直後は動いている");
        worker.set_background_paused(true);
        assert!(worker.background_is_paused());
        worker.set_background_paused(false);
        assert!(!worker.background_is_paused());
    }

    #[test]
    fn unknown_duration_makes_every_seek_strip_key_action_a_state_preserving_no_op() {
        use crate::video::seek_strip_layout::{SeekStripCycleSet, SeekStripSpan, SeekStripView};

        let current = SeekStripView::showing(
            crate::settings::VideoSeekStripMode::Waveform,
            SeekStripSpan::Whole,
        );
        let last_choice = crate::settings::VideoSeekStripMode::Waveform;
        let last_span = SeekStripSpan::Whole;
        let cycle_set = SeekStripCycleSet::default();
        for action in VIDEO_SEEK_STRIP_ACTIONS {
            assert_eq!(
                requested_video_seek_strip_view(
                    action,
                    current,
                    last_choice,
                    last_span,
                    cycle_set,
                    false
                ),
                None,
                "{action:?} must not change the remembered strip state"
            );
        }

        // 内容を指名する操作は表示範囲を持ち越す。場面と波形を往復するたびに全体表示が
        // 周辺表示へ戻ると、選び直しが要る。
        assert_eq!(
            requested_video_seek_strip_view(
                KeyAction::VideoSeekStripThumbnails,
                current,
                last_choice,
                last_span,
                cycle_set,
                true,
            ),
            Some(SeekStripView::showing(
                crate::settings::VideoSeekStripMode::Thumbnails,
                SeekStripSpan::Whole
            ))
        );
    }

    /// `Shift+S` は 5 値を巡回する。巡回から外したモードは飛ばし、外れているモードを
    /// メニューから選んでいても行き止まりにしない。
    #[test]
    fn the_cycle_key_walks_the_enabled_modes_and_then_hides_the_strip() {
        use crate::video::seek_strip_layout::{
            SEEK_STRIP_SHOWING_ORDER, SeekStripCycleSet, SeekStripView,
        };

        let last_choice = crate::settings::VideoSeekStripMode::Thumbnails;
        let last_span = crate::video::seek_strip_layout::SeekStripSpan::Window;
        let cycle_set = SeekStripCycleSet::default();
        let mut view = SeekStripView::Hidden;
        for expected in SEEK_STRIP_SHOWING_ORDER {
            view = requested_video_seek_strip_view(
                KeyAction::VideoSeekStripCycle,
                view,
                last_choice,
                last_span,
                cycle_set,
                true,
            )
            .expect("表示できる動画では巡回する");
            assert_eq!(view, SeekStripView::Showing(expected));
        }
        assert_eq!(
            requested_video_seek_strip_view(
                KeyAction::VideoSeekStripCycle,
                view,
                last_choice,
                last_span,
                cycle_set,
                true,
            ),
            Some(SeekStripView::Hidden)
        );
    }

    /// 非表示から戻す操作は、**利用者が最後に選んだ表示範囲**へ戻す。
    ///
    /// `SeekStripView::Hidden.span()` は寸法解決用の既定値 (周辺) を返す綴りで、選択の記憶では
    /// ない。これを復元値に使っていたので、メニューで「波形 (全体)」を選び、トグルキーで閉じて
    /// 同じキーで開き直すだけで「波形 (周辺)」へ落ちていた。上ドラッグの `open_video_seek_strip`
    /// は保存済み span を使うため、同じ操作でも入口で結果が違っていた (F07)。
    #[test]
    fn reopening_a_hidden_strip_restores_the_span_the_user_last_chose() {
        use crate::video::seek_strip_layout::{SeekStripCycleSet, SeekStripSpan, SeekStripView};

        let cycle_set = SeekStripCycleSet::default();
        let last_choice = crate::settings::VideoSeekStripMode::Waveform;

        for action in [
            KeyAction::VideoSeekStripToggle,
            KeyAction::VideoSeekStripWaveform,
            KeyAction::VideoSeekStripThumbnails,
        ] {
            let restored = requested_video_seek_strip_view(
                action,
                SeekStripView::Hidden,
                last_choice,
                SeekStripSpan::Whole,
                cycle_set,
                true,
            )
            .expect("表示できる動画では戻せる");
            assert_eq!(
                restored.span(),
                SeekStripSpan::Whole,
                "{action:?} は最後に選んだ表示範囲へ戻す"
            );
        }

        // 記憶が周辺表示なら周辺で戻る (全体を既定にしたわけではない)。
        assert_eq!(
            requested_video_seek_strip_view(
                KeyAction::VideoSeekStripToggle,
                SeekStripView::Hidden,
                last_choice,
                SeekStripSpan::Window,
                cycle_set,
                true,
            )
            .map(SeekStripView::span),
            Some(SeekStripSpan::Window)
        );
    }
}

#[cfg(all(test, windows))]
mod seek_strip_range_persist_audit {
    /// ホイールでレンジを変える関数は保存しない。書くのはセッションを閉じる 1 箇所だけ。
    ///
    /// 欠陥はwheel batchの各ノッチ適用時に毎回 `Settings::save` を呼んでいたことで、
    /// 実測は既定設定 1.3ms / VST3 プラグイン状態 1MB を持つ環境で 17ms (= 1 フレーム超)。
    /// 保存 1 回分のコストを測るテストは環境で揺れるので、**どの関数の中で保存するか**を
    /// 見る (2026-08-29 レビュー R-06)。
    #[test]
    fn the_wheel_defers_the_write_and_only_the_teardown_persists_it() {
        let src = std::fs::read_to_string("src/app/native_video.rs")
            .expect("src/app/native_video.rs を読めない (cwd はクレート root のはず)");

        // 綴りを分けて持つ。1 つの文字列にすると、この検査自身の行が引っかかる。
        let save_call = concat!("self.settings", ".save()");
        let generation_field = concat!("range_edited", "_at_save_generation");

        let mut current_fn = "<ファイル先頭>";
        let mut wheel_saves = Vec::new();
        let mut wheel_records_generation = false;
        let mut teardown_save_is_guarded = false;
        let mut saw_guard_line = false;
        for (lineno, line) in src.lines().enumerate() {
            // rustfmt 済みなので、メソッドの `fn` は必ずインデント 4。
            if let Some(rest) = line.strip_prefix("    ")
                && !rest.starts_with(' ')
                && let Some(after_fn) = rest
                    .strip_prefix("fn ")
                    .or_else(|| rest.strip_prefix("pub(crate) fn "))
                    .or_else(|| rest.strip_prefix("pub(super) fn "))
                    .or_else(|| rest.strip_prefix("pub fn "))
            {
                current_fn = after_fn.split(['(', '<']).next().unwrap_or(after_fn);
                saw_guard_line = false;
            }
            // doc コメントや通常コメントの中の言及は呼び出しではない。
            let trimmed = line.trim_start();
            if trimmed.starts_with("//") {
                continue;
            }
            match current_fn {
                "step_video_seek_strip_ranges" => {
                    if line.contains(save_call) {
                        wheel_saves.push(lineno + 1);
                    }
                    if line.contains(generation_field) {
                        wheel_records_generation = true;
                    }
                }
                "stop_video_seek_strip_session" => {
                    if line.contains(generation_field) {
                        saw_guard_line = true;
                    }
                    if line.contains(save_call) && saw_guard_line {
                        teardown_save_is_guarded = true;
                    }
                }
                _ => {}
            }
        }

        assert!(
            wheel_saves.is_empty(),
            concat!(
                "ホイール 1 ノッチごとに設定を保存している: {:?} 行目. ",
                "メモリ上の settings だけ進めて、書くのは閉じるときの 1 回にすること。"
            ),
            wheel_saves
        );
        assert!(
            wheel_records_generation,
            concat!(
                "ホイールが保存世代を記録していない。記録しないと、閉じるときに ",
                "「変えたのか」「他の save が既に書いたのか」を区別できない。"
            )
        );
        assert!(
            teardown_save_is_guarded,
            concat!(
                "セッション終了時の保存が世代判定に守られていない。無条件に書くと、",
                "レンジを触っていない開閉でも毎回 SQLite transaction が走る。"
            )
        );
    }
}

#[cfg(all(test, windows))]
mod native_video_fault_swap_tests {
    use super::*;
    use crate::app::tests::phase_c_support::{AppTestEnv, setup_app};
    use crate::video::VideoPlayer;

    fn fixture() -> AppTestEnv {
        let mut app = setup_app();
        let paths = [
            app.tmp.path().join("from.mp4"),
            app.tmp.path().join("target.mp4"),
        ];
        app.items = paths.iter().cloned().map(GridItem::Video).collect();
        app.thumbnails = vec![crate::app::ThumbnailState::Pending; 2];
        app.image_metas = vec![None; 2];
        app.rebuild_visible_indices();
        app.fullscreen_idx = Some(0);
        app.settings.audio_normalize_enabled = false;
        app.settings.video_hw_decode = false;
        app.fs_cache.insert(
            0,
            FsCacheEntry::Video {
                player: Box::new(VideoPlayer::stream_ready_disconnected_for_test(
                    paths[0].clone(),
                )),
                load_seq: 0,
            },
        );
        app
    }

    fn player(app: &crate::app::App, idx: usize) -> &VideoPlayer {
        match app.fs_cache.get(&idx) {
            Some(FsCacheEntry::Video { player, .. }) => player,
            _ => panic!("missing player at {idx}"),
        }
    }

    fn add_siblings(
        app: &mut crate::app::App,
        ctx: &egui::Context,
    ) -> Vec<(crate::app::ViewerContextId, usize)> {
        let configure = |viewer: &mut crate::app::App| {
            viewer.items = vec![GridItem::Video(PathBuf::from("sibling.mp4"))];
            viewer.thumbnails = vec![crate::app::ThumbnailState::Pending];
            viewer.image_metas = vec![None];
            viewer.fullscreen_idx = Some(0);
            viewer.fs_cache.insert(
                0,
                FsCacheEntry::Video {
                    player: Box::new(VideoPlayer::stream_ready_disconnected_for_test(
                        PathBuf::from("sibling.mp4"),
                    )),
                    load_seq: 135,
                },
            );
            viewer.fs_cache.insert(99, FsCacheEntry::Failed);
        };
        let active = app.build_active_context_for_test(
            Some(11351),
            crate::app::DetachedSource::Video,
            configure,
        );
        let parked = app.push_window_context_for_test(ctx, 11352, configure);
        app.transition_detached_window_state(
            11352,
            crate::app::DetachedWindowState::ParkedLive,
            "fault_swap_test",
        );
        [active, parked]
            .into_iter()
            .map(|owner| {
                let identity = app
                    .with_viewer_context_state(owner, |viewer| {
                        player(viewer, 0).native_output_identity_for_test().unwrap()
                    })
                    .unwrap();
                (owner, identity)
            })
            .collect()
    }

    fn assert_siblings_unchanged(
        app: &mut crate::app::App,
        siblings: &[(crate::app::ViewerContextId, usize)],
    ) {
        for &(owner, identity) in siblings {
            app.with_viewer_context_state(owner, |viewer| {
                assert_eq!(viewer.fullscreen_idx, Some(0));
                assert_eq!(viewer.fs_cache.len(), 2);
                assert!(matches!(
                    viewer.fs_cache.get(&99),
                    Some(FsCacheEntry::Failed)
                ));
                assert!(matches!(
                    viewer.fs_cache.get(&0),
                    Some(FsCacheEntry::Video { load_seq: 135, .. })
                ));
                assert_eq!(
                    player(viewer, 0).native_output_identity_for_test(),
                    Some(identity)
                );
                assert!(player(viewer, 0).reusable_for_swap());
            })
            .unwrap();
        }
    }

    fn reject_faulted_swap(route: &str) {
        let mut app = fixture();
        let ctx = egui::Context::default();
        let siblings = add_siblings(&mut app, &ctx);
        app.settings.video_seek_strip_state = crate::settings::VideoSeekStripState::Waveform;
        let identity = player(&app, 0).native_output_identity_for_test();
        player(&app, 0).mark_native_output_faulted_for_test();
        let (started, opens) = VideoPlayer::with_disconnected_opens_for_test(|| match route {
            "fast" => app.try_start_native_video_fast_swap(
                &ctx,
                1,
                None,
                false,
                crate::app::HistoryTrigger::UserChosen,
            ),
            "tile" => {
                app.video_tile_mode_active = true;
                app.try_start_video_tile_fast_swap(&ctx, 1)
            }
            "deferred" => app.defer_native_video_source_swap_until_decoder_free(
                &ctx,
                1,
                None,
                false,
                false,
                "navigation",
                crate::app::HistoryTrigger::UserChosen,
            ),
            _ => unreachable!(),
        });
        assert!(
            !started,
            "faulted {route} must use the existing cannot-swap result"
        );
        assert!(
            opens.is_empty(),
            "rejection must not build a decoder/player"
        );
        assert_eq!(app.fullscreen_idx, Some(0));
        assert_eq!(
            player(&app, 0).native_output_identity_for_test(),
            identity,
            "must not take the old output"
        );
        assert!(!player(&app, 0).reusable_for_swap());
        assert!(app.native_video_source_swap_pending.is_none());
        assert!(app.native_video_fast_swap_pending.is_none());
        assert!(app.video_tile_swap_pending.is_none());
        assert_eq!(
            app.settings.video_seek_strip_state,
            crate::settings::VideoSeekStripState::Waveform
        );
        assert_siblings_unchanged(&mut app, &siblings);
    }

    #[test]
    fn faulted_fast_swap_leaves_output_attached_and_sibling_caches_unchanged() {
        reject_faulted_swap("fast");
    }

    #[test]
    fn faulted_tile_swap_leaves_output_attached_and_sibling_caches_unchanged() {
        reject_faulted_swap("tile");
    }

    #[test]
    fn faulted_deferred_swap_leaves_output_attached_and_sibling_caches_unchanged() {
        reject_faulted_swap("deferred");
    }

    #[test]
    fn deferred_swap_fault_before_completion_never_builds_or_attaches_successor() {
        let mut app = fixture();
        let ctx = egui::Context::default();
        let siblings = add_siblings(&mut app, &ctx);
        app.settings.video_seek_strip_state = crate::settings::VideoSeekStripState::Waveform;
        assert!(app.defer_native_video_source_swap_until_decoder_free(
            &ctx,
            1,
            None,
            false,
            false,
            "navigation",
            crate::app::HistoryTrigger::UserChosen
        ));
        app.native_video_source_swap_pending
            .as_ref()
            .unwrap()
            .native_output
            .mark_faulted_for_test();
        let (_, opens) = VideoPlayer::with_disconnected_opens_for_test(|| {
            app.poll_native_video_source_swap_pending(&ctx)
        });
        assert!(
            opens.is_empty(),
            "fault check must precede successor creation"
        );
        assert!(app.native_video_source_swap_pending.is_none());
        assert!(
            !app.fs_cache.contains_key(&1),
            "no successor may own the faulted output"
        );
        assert!(app.fullscreen_idx.is_none());
        assert_eq!(
            app.settings.video_seek_strip_state,
            crate::settings::VideoSeekStripState::Waveform
        );
        assert_siblings_unchanged(&mut app, &siblings);
    }

    #[test]
    fn healthy_fast_and_tile_swap_transfer_the_same_output_identity() {
        for tile in [false, true] {
            let mut app = fixture();
            let ctx = egui::Context::default();
            let identity = player(&app, 0).native_output_identity_for_test();
            let (started, opens) = VideoPlayer::with_disconnected_opens_for_test(|| {
                app.video_tile_mode_active = tile;
                if tile {
                    app.try_start_video_tile_fast_swap(&ctx, 1)
                } else {
                    let started = app.try_start_native_video_fast_swap(
                        &ctx,
                        1,
                        None,
                        false,
                        crate::app::HistoryTrigger::UserChosen,
                    );
                    // Navigation always coalesces through deferred swap, even with a free
                    // decoder slot. Its completion must preserve the same output too.
                    assert!(started);
                    let pending = app.native_video_source_swap_pending.as_mut().unwrap();
                    assert_eq!(Some(pending.native_output.identity_for_test()), identity);
                    pending.requested_at -= std::time::Duration::from_secs(1);
                    app.poll_native_video_source_swap_pending(&ctx);
                    started
                }
            });
            assert!(started);
            assert_eq!(
                opens,
                [false],
                "swap builds a decoder without a fresh presenter"
            );
            assert_eq!(player(&app, 1).native_output_identity_for_test(), identity);
            assert!(player(&app, 1).reusable_for_swap());
            assert!(!app.fs_cache.contains_key(&0));
        }
    }

    #[test]
    fn healthy_deferred_swap_transfers_the_same_output_identity() {
        let mut app = fixture();
        let ctx = egui::Context::default();
        let identity = player(&app, 0).native_output_identity_for_test();
        assert!(app.defer_native_video_source_swap_until_decoder_free(
            &ctx,
            1,
            None,
            false,
            false,
            "navigation",
            crate::app::HistoryTrigger::UserChosen
        ));
        let pending = app.native_video_source_swap_pending.as_mut().unwrap();
        assert_eq!(Some(pending.native_output.identity_for_test()), identity);
        pending.requested_at -= std::time::Duration::from_secs(1);
        let (_, opens) = VideoPlayer::with_disconnected_opens_for_test(|| {
            app.poll_native_video_source_swap_pending(&ctx)
        });
        assert_eq!(opens, [false]);
        assert!(app.native_video_source_swap_pending.is_none());
        assert_eq!(player(&app, 1).native_output_identity_for_test(), identity);
        assert!(player(&app, 1).reusable_for_swap());
    }

    #[test]
    fn explicit_open_after_fault_uses_fresh_output_and_preserves_seek_strip_and_siblings() {
        let mut app = fixture();
        let ctx = egui::Context::default();
        let siblings = add_siblings(&mut app, &ctx);
        app.settings.video_seek_strip_state = crate::settings::VideoSeekStripState::Waveform;
        player(&app, 0).mark_native_output_faulted_for_test();
        // A weak reference retains the allocation's identity without keeping the output alive.
        let old_lifetime = player(&app, 0).native_output_lifetime_for_test();
        // Use the normal fullscreen load boundary with a null owner. Monitor lookup is read-only;
        // the scoped open fixture never creates an HWND, starts audio, or decodes real media.
        app.main_hwnd = Some(0);
        app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
        app.fullscreen_idx = Some(1);
        let old_identity = player(&app, 0).native_output_identity_for_test();
        let (_, opens) = VideoPlayer::with_disconnected_opens_for_test(|| app.start_fs_load(1));
        assert_eq!(
            opens,
            [true],
            "normal explicit open must request a new native output"
        );
        assert!(
            !app.fs_cache.contains_key(&0),
            "normal open drops the faulted player"
        );
        assert!(player(&app, 1).reusable_for_swap());
        assert!(player(&app, 1).native_output_identity_for_test().is_some());
        assert!(
            old_lifetime.upgrade().is_none(),
            "the faulted output was dropped"
        );
        assert_ne!(
            player(&app, 1).native_output_identity_for_test(),
            old_identity
        );
        assert_eq!(
            app.settings.video_seek_strip_state,
            crate::settings::VideoSeekStripState::Waveform
        );
        assert_siblings_unchanged(&mut app, &siblings);
    }
}

#[cfg(all(test, windows))]
mod section1463_close_route_tests {
    use super::*;
    use crate::app::detached_window_manager::DetachedWindowPurpose;
    use crate::app::external_open::MainReturn;
    use crate::app::tests::phase_c_support::{AppTestEnv, setup_app};
    use crate::video::native_window::{NativeVideoKeyEvent, NativeVideoWindowEvent};
    use crate::video::{NativeUiProbeForTest, NativeVideoOutputEvent, VideoPlayer};

    const WINDOW: u64 = 1_463_901;

    fn fixture() -> AppTestEnv {
        fixture_for(DetachedWindowPurpose::BrowserView, MainReturn::Minimize)
    }

    fn fixture_for(purpose: DetachedWindowPurpose, main_return: MainReturn) -> AppTestEnv {
        let mut app = setup_app();
        app.items = vec![
            GridItem::Video(app.tmp.path().join("source.mp4")),
            GridItem::Video(app.tmp.path().join("next.mp4")),
        ];
        app.thumbnails = vec![ThumbnailState::Pending; 2];
        app.image_metas = vec![None; 2];
        app.visible_indices = vec![0, 1];
        app.selected = Some(0);
        app.fullscreen_idx = Some(0);
        app.settings.audio_normalize_enabled = false;
        app.viewer_presentation = ViewerPresentation::DetachedWindow;
        app.fs_viewport_presentation = Some(ViewerPresentation::DetachedWindow);
        app.detached_window_manager
            .create_with_purpose(WINDOW, true, purpose, main_return)
            .unwrap();
        app.begin_mounted_detached_session_for_test(WINDOW, DetachedSource::Video);
        let path = app.items[0].file_operation_path().unwrap().to_path_buf();
        app.fs_cache.insert(
            0,
            FsCacheEntry::Video {
                player: Box::new(VideoPlayer::stream_ready_disconnected_for_test(path)),
                load_seq: 0,
            },
        );
        app.video_presentation_transition
            .reset_stable(ViewerPresentation::DetachedWindow);
        app
    }

    fn key(virtual_key: u32) -> NativeVideoKeyEvent {
        NativeVideoKeyEvent {
            receipt: crate::mouse_seek_debug::test_receipt(1),
            virtual_key,
            scan_code: 0,
            extended: false,
            shift: false,
            ctrl: false,
            alt: false,
            repeat: false,
        }
    }

    fn expected_owner(app: &App) -> DetachedCloseOwner {
        app.projected_detached_close_owner(ViewerCloseCause::User)
            .unwrap()
    }

    fn install_swap(app: &mut App, parked: bool) -> NativeUiProbeForTest {
        let (probe, output) = match app.fs_cache.get_mut(&0).unwrap() {
            FsCacheEntry::Video { player, .. } => {
                let probe = player.install_native_ui_probe_for_test();
                (probe, player.take_native_output().unwrap())
            }
            _ => unreachable!(),
        };
        app.fs_cache.remove(&0);
        app.fullscreen_idx = Some(1);
        let now = std::time::Instant::now();
        app.native_video_source_swap_pending = Some(Box::new(NativeVideoSourceSwapPending {
            from_idx: 0,
            from_path: app.items[0].file_operation_path().unwrap().to_path_buf(),
            target_idx: 1,
            target_path: app.items[1].file_operation_path().unwrap().to_path_buf(),
            native_output: output,
            autoplay_override: None,
            ignore_resume: false,
            show_preparing_overlay: false,
            reason: "tile",
            requested_at: now,
            deadline: now + std::time::Duration::from_secs(10),
            input_seq: app.input_seq,
            history_trigger: HistoryTrigger::UserChosen,
            cursor_state: app.fullscreen_cursor_state(),
            parked_live_window_id: parked.then_some(WINDOW),
            audio_mode_after_swap: false,
        }));
        probe
    }

    const RECLAIM_MAIN: u64 = 1_463_902;
    const RECLAIM_PRESENTER: u64 = 1_463_903;

    fn main_reclaim_fixture(presentation: ViewerPresentation) -> AppTestEnv {
        let mut app = setup_app();
        app.items = vec![GridItem::Video(app.tmp.path().join("main.mp4"))];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.image_metas = vec![None];
        app.visible_indices = vec![0];
        app.selected = Some(0);
        app.fullscreen_idx = Some(0);
        app.settings.auto_fullscreen_zip_pdf = false;
        app.settings.video_in_window_mode = presentation == ViewerPresentation::MainWindow;
        app.native_video_in_window_active = presentation == ViewerPresentation::MainWindow;
        app.viewer_presentation = presentation;
        app.fs_viewport_presentation = Some(presentation);
        app.main_hwnd = Some(RECLAIM_MAIN as isize);
        app.video_presentation_transition.reset_stable(presentation);
        app
    }

    fn drain_reclaim_without_desktop(app: &mut App, ctx: &egui::Context) {
        app.process_pending_main_foreground_reclaim_with(
            ctx,
            |_| false,
            |target| {
                let (before, after) = crate::test_native_focus::claim_foreground(target);
                crate::video::native_window::ForegroundClaimReport {
                    target_hwnd: target,
                    foreground_hwnd: before,
                    post_foreground_hwnd: after,
                    ..Default::default()
                }
            },
        );
    }

    fn assert_no_main_reclaim(app: &mut App, ctx: &egui::Context) {
        assert!(!app.pending_main_foreground_reclaim);
        assert_eq!(app.pending_main_foreground_reclaim_after_hwnd, 0);
        assert!(app.pending_main_foreground_reclaim_force_at.is_none());
        drain_reclaim_without_desktop(app, ctx);
        assert!(crate::test_native_focus::requests().is_empty());
    }

    fn close_reclaim_fixture(
        app: &mut App,
        ctx: &egui::Context,
        route: &str,
    ) -> DetachedCloseOwner {
        match route {
            "close" => {
                let result = app.handle_fullscreen_close_request_owned();
                assert_eq!(result.outcome, FullscreenCloseRequestOutcome::ClosedNow);
                result.detached_close_owner.unwrap()
            }
            "native-x" => app
                .handle_native_video_output_event(
                    ctx,
                    0,
                    0,
                    NativeVideoOutputEvent::Window(NativeVideoWindowEvent::CloseRequested {
                        generation: 0,
                    }),
                )
                .unwrap(),
            "detached-x" => {
                let (accepted, owner) = app
                    .accept_active_detached_window_close(ctx, WINDOW, "section1463_reclaim_x")
                    .unwrap();
                assert!(accepted);
                owner.unwrap()
            }
            "egui-video" => {
                let VideoKeyActionResult::Accepted(action) = app.execute_video_key_action(
                    ctx,
                    0,
                    KeyAction::VideoCloseFullscreen,
                    VideoKeyActionSurface::EguiVideo,
                ) else {
                    panic!("video close rejected");
                };
                action.detached_close_owner.unwrap()
            }
            "source-swap" => {
                let probe = install_swap(app, false);
                probe.send_event(NativeVideoOutputEvent::CloseFullscreen { generation: 0 });
                app.drain_native_video_source_swap_pending_events(ctx)
                    .unwrap()
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn section1463_external_video_close_never_schedules_or_claims_main_foreground() {
        for main_return in [
            MainReturn::Minimize,
            MainReturn::Tray,
            MainReturn::NotRunning,
        ] {
            for route in [
                "close",
                "native-x",
                "detached-x",
                "egui-video",
                "source-swap",
            ] {
                let _focus = crate::test_native_focus::scoped(RECLAIM_PRESENTER, 0, true);
                let mut app = fixture_for(DetachedWindowPurpose::BrowserView, main_return);
                app.main_hwnd = Some(RECLAIM_MAIN as isize);
                let ctx = egui::Context::default();
                let owner = expected_owner(&app);
                assert!(!app.native_video_fullscreen_active_for_main_backdrop());
                assert_eq!(close_reclaim_fixture(&mut app, &ctx, route), owner);
                assert!(app.fullscreen_idx.is_none());
                assert!(app.active_detached_session.is_none());
                assert!(app.detached_window_manager.runtime(WINDOW).is_none());
                assert_no_main_reclaim(&mut app, &ctx);
            }
        }
    }

    #[test]
    fn section1463_normal_detached_video_close_never_schedules_or_claims_main_foreground() {
        for media_window in [false, true] {
            for route in ["close", "native-x", "detached-x"] {
                let _focus = crate::test_native_focus::scoped(RECLAIM_PRESENTER, 0, true);
                let mut app = fixture_for(DetachedWindowPurpose::Normal, MainReturn::Keep);
                app.settings.detached_viewer_enabled = !media_window;
                app.settings.fullfeature_media_window = media_window;
                app.main_hwnd = Some(RECLAIM_MAIN as isize);
                let ctx = egui::Context::default();
                let owner = expected_owner(&app);
                assert_eq!(close_reclaim_fixture(&mut app, &ctx, route), owner);
                assert!(app.fullscreen_idx.is_none());
                assert_no_main_reclaim(&mut app, &ctx);
            }
        }
    }

    #[test]
    fn section1463_at_rest_detached_video_x_does_not_reclaim_main_foreground() {
        for purpose in [
            DetachedWindowPurpose::Normal,
            DetachedWindowPurpose::BrowserView,
        ] {
            let _focus = crate::test_native_focus::scoped(RECLAIM_PRESENTER, 0, true);
            let mut app = setup_app();
            let ctx = egui::Context::default();
            app.main_hwnd = Some(RECLAIM_MAIN as isize);
            app.detached_window_manager
                .create_with_purpose(WINDOW, false, purpose, MainReturn::Keep)
                .unwrap();
            let path = app.tmp.path().join("at-rest.mp4");
            let context =
                app.build_active_context_for_test(Some(WINDOW), DetachedSource::Video, |owner| {
                    owner.items = vec![GridItem::Video(path)];
                    owner.thumbnails = vec![ThumbnailState::Pending];
                    owner.image_metas = vec![None];
                    owner.visible_indices = vec![0];
                    owner.fullscreen_idx = Some(0);
                    owner.viewer_presentation = ViewerPresentation::DetachedWindow;
                    owner.fs_viewport_presentation = Some(ViewerPresentation::DetachedWindow);
                    owner
                        .video_presentation_transition
                        .reset_stable(ViewerPresentation::DetachedWindow);
                });
            assert!(app.active_detached_context_is_at_rest());
            let owner = app
                .capture_detached_close_owner(
                    App::detached_session_lease(WINDOW),
                    ViewerCloseCause::User,
                )
                .unwrap();
            assert_eq!(close_reclaim_fixture(&mut app, &ctx, "detached-x"), owner);
            assert_eq!(
                app.viewer_context_residence(context),
                ContextResidence::Retired
            );
            assert!(app.active_detached_session.is_none());
            assert!(app.detached_window_manager.runtime(WINDOW).is_none());
            assert_no_main_reclaim(&mut app, &ctx);
        }
    }

    #[test]
    fn section1463_main_video_close_preserves_fullscreen_and_foreground_reclaim_conditions() {
        for presentation in [
            ViewerPresentation::Fullscreen,
            ViewerPresentation::MainWindow,
        ] {
            for (foreground, owned) in [(RECLAIM_PRESENTER, true), (99, false), (0, false)] {
                let _focus = crate::test_native_focus::scoped(foreground, 0, owned);
                let mut app = main_reclaim_fixture(presentation);
                let ctx = egui::Context::default();
                let result = app.handle_fullscreen_close_request_owned();
                assert_eq!(result.outcome, FullscreenCloseRequestOutcome::ClosedNow);
                assert!(result.detached_close_owner.is_none());
                assert!(app.fullscreen_idx.is_none());
                let reclaim = presentation == ViewerPresentation::Fullscreen && owned;
                assert_eq!(app.pending_main_foreground_reclaim, reclaim);
                if reclaim {
                    assert!(app.pending_main_foreground_reclaim_force_at.is_some());
                    // No HWND is created by this fixture. Supply the captured
                    // presenter's destruction witness to exercise the real
                    // consumer with a recorded foreground request as well.
                    app.pending_main_foreground_reclaim_after_hwnd = RECLAIM_PRESENTER;
                    drain_reclaim_without_desktop(&mut app, &ctx);
                    assert_eq!(crate::test_native_focus::requests(), [RECLAIM_MAIN]);
                    assert!(!app.pending_main_foreground_reclaim);
                } else {
                    assert_no_main_reclaim(&mut app, &ctx);
                }
            }
        }
    }

    #[test]
    fn section1463_audio_mode_close_captures_display_before_music_state_is_cleared() {
        let _focus = crate::test_native_focus::scoped(RECLAIM_PRESENTER, 0, true);
        let mut app = main_reclaim_fixture(ViewerPresentation::Fullscreen);
        app.video_audio_mode = Some(0);
        assert!(!app.native_video_fullscreen_active_for_main_backdrop());
        let ctx = egui::Context::default();
        assert_eq!(
            app.handle_fullscreen_close_request_owned().outcome,
            FullscreenCloseRequestOutcome::ClosedNow
        );
        assert!(app.video_audio_mode.is_none());
        assert_no_main_reclaim(&mut app, &ctx);
    }

    #[test]
    fn section1463_external_video_deferred_terminal_close_does_not_reclaim_main() {
        for main_return in [
            MainReturn::Minimize,
            MainReturn::Tray,
            MainReturn::NotRunning,
        ] {
            let _focus = crate::test_native_focus::scoped(RECLAIM_PRESENTER, 0, true);
            let mut app = fixture_for(DetachedWindowPurpose::BrowserView, main_return);
            app.main_hwnd = Some(RECLAIM_MAIN as isize);
            let ctx = egui::Context::default();
            let owner = expected_owner(&app);
            app.video_presentation_transition.request_transition(
                ViewerPresentation::Fullscreen,
                false,
                false,
                0,
                None,
                None,
            );
            let result = app.handle_fullscreen_close_request_owned();
            assert_eq!(
                result.outcome,
                FullscreenCloseRequestOutcome::DeferredTerminalClose
            );
            assert!(result.detached_close_owner.is_none());
            assert!(app.fullscreen_idx.is_some());
            assert_no_main_reclaim(&mut app, &ctx);
            let terminal = app.execute_video_presentation_transition_effects_owned(&ctx);
            assert_eq!(
                terminal.outcome,
                PresentationEffectsOutcome::ClosedFullscreen
            );
            assert_eq!(terminal.detached_close_owner, Some(owner));
            assert!(app.fullscreen_idx.is_none());
            assert_no_main_reclaim(&mut app, &ctx);
        }
    }

    #[test]
    fn section1463_transition_terminal_close_reclaim_follows_last_committed_display() {
        use crate::app::presentation_transition::DetachedHostLease;

        for from_detached in [false, true] {
            // Before prepare, awaiting native, awaiting commit, awaiting retire.
            for stage in 0..4 {
                let _focus = crate::test_native_focus::scoped(RECLAIM_PRESENTER, 0, true);
                let mut app = if from_detached {
                    fixture_for(DetachedWindowPurpose::Normal, MainReturn::Keep)
                } else {
                    main_reclaim_fixture(ViewerPresentation::Fullscreen)
                };
                app.main_hwnd = Some(RECLAIM_MAIN as isize);
                let ctx = egui::Context::default();
                let target = if from_detached {
                    ViewerPresentation::Fullscreen
                } else {
                    app.detached_window_manager
                        .create_with_purpose(
                            WINDOW,
                            true,
                            DetachedWindowPurpose::Normal,
                            MainReturn::Keep,
                        )
                        .unwrap();
                    app.bind_mounted_context_for_test(WINDOW);
                    ViewerPresentation::DetachedWindow
                };
                let lease = DetachedHostLease {
                    session: App::detached_session_lease(WINDOW),
                    host: Some(DetachedHostClaim {
                        lease: App::detached_session_lease(WINDOW),
                        incarnation: 1,
                        hwnd: WINDOW,
                    }),
                };
                let request_id = app.video_presentation_transition.request_transition(
                    target,
                    false,
                    false,
                    0,
                    from_detached.then_some(lease),
                    (!from_detached).then_some(lease),
                );
                app.video_presentation_transition.take_effects();
                if stage >= 1 {
                    app.video_presentation_transition.drive();
                    assert!(matches!(
                        app.video_presentation_transition.take_effects().as_slice(),
                        [PresentationTransitionEffect::PrepareNative { .. }]
                    ));
                }
                if stage >= 2 {
                    app.video_presentation_transition.dispatch(
                        PresentationTransitionEvent::NativeReady {
                            request_id,
                            candidate: PresentationCandidate {
                                presenter_hwnd: RECLAIM_PRESENTER,
                                native_generation: 7,
                                host_hwnd: if from_detached { 0 } else { WINDOW },
                                requires_retire: true,
                            },
                        },
                    );
                    app.video_presentation_transition.drive();
                    assert!(matches!(
                        app.video_presentation_transition.take_effects().as_slice(),
                        [PresentationTransitionEffect::PublishNative { .. }]
                    ));
                }
                if stage >= 3 {
                    app.video_presentation_transition.dispatch(
                        PresentationTransitionEvent::NativeCommitted {
                            request_id,
                            candidate_generation: 7,
                        },
                    );
                    // Publish the real App presentation effect. This fixture
                    // has no native candidate to show or retire on the desktop.
                    for effect in app.video_presentation_transition.take_effects() {
                        if matches!(
                            effect,
                            PresentationTransitionEffect::ApplyPresentation { .. }
                        ) {
                            app.execute_video_presentation_host_effect(&ctx, effect);
                        }
                    }
                }
                let committed_display = if stage >= 3 {
                    target
                } else if from_detached {
                    ViewerPresentation::DetachedWindow
                } else {
                    ViewerPresentation::Fullscreen
                };
                assert_eq!(app.viewer_presentation, committed_display);
                assert!(app.video_presentation_transition.is_transitioning());
                assert_eq!(
                    app.handle_fullscreen_close_request_owned().outcome,
                    FullscreenCloseRequestOutcome::DeferredTerminalClose
                );
                assert!(!app.pending_main_foreground_reclaim);
                assert_eq!(
                    app.video_presentation_transition.current(),
                    committed_display
                );
                assert_eq!(
                    app.execute_video_presentation_transition_effects_owned(&ctx)
                        .outcome,
                    PresentationEffectsOutcome::ClosedFullscreen
                );
                assert!(app.fullscreen_idx.is_none());
                let reclaim = committed_display == ViewerPresentation::Fullscreen;
                assert_eq!(
                    app.pending_main_foreground_reclaim, reclaim,
                    "from_detached={from_detached} stage={stage}"
                );
                if !reclaim {
                    assert_no_main_reclaim(&mut app, &ctx);
                }
            }
        }
    }

    #[test]
    fn section1463_native_window_and_hud_close_return_the_captured_owner() {
        for window_event in [false, true] {
            for borderless in [false, true] {
                let mut app = fixture();
                let ctx = egui::Context::default();
                let owner = expected_owner(&app);
                if borderless {
                    app.toggle_detached_viewer_borderless_fullscreen(&ctx);
                }
                let event = if window_event {
                    NativeVideoOutputEvent::Window(NativeVideoWindowEvent::CloseRequested {
                        generation: 0,
                    })
                } else {
                    NativeVideoOutputEvent::CloseFullscreen { generation: 0 }
                };
                let result = app.handle_native_video_output_event(&ctx, 0, 0, event);
                assert_eq!(result, Some(owner));
                assert!(app.fullscreen_idx.is_none());
                assert!(app.detached_window_manager.runtime(WINDOW).is_none());
                assert_eq!(owner.main_return, MainReturn::Minimize);
            }
        }
    }

    #[test]
    fn section1463_native_escape_custom_close_and_short_right_click_return_owner() {
        for route in ["escape", "custom-key", "right-click"] {
            let mut app = fixture();
            let ctx = egui::Context::default();
            let owner = expected_owner(&app);
            let result = match route {
                "escape" => app.handle_native_video_key_event(&ctx, 0, key(0x1b)),
                "custom-key" => {
                    app.keymap = crate::keymap::Keymap::from_ini_str(
                        "[FsVideo]\nVideoCloseFullscreen = F16\n",
                    );
                    app.handle_native_video_key_event(&ctx, 0, key(0x7f))
                }
                "right-click" => {
                    app.settings.ring_shortcuts.short_right_click_video =
                        crate::ring_shortcut::ViewerShortRightClickAction::CloseFullscreen;
                    app.handle_native_video_short_right_click(
                        &ctx,
                        crate::ring_shortcut::RightDragOwner::Root,
                        0,
                        egui::pos2(8.0, 8.0),
                    )
                }
                _ => unreachable!(),
            };
            assert_eq!(result, Some(owner), "{route}");
            assert!(app.fullscreen_idx.is_none(), "{route}");
        }
    }

    #[test]
    fn section1463_native_stale_close_emits_no_owner_and_keeps_the_viewer() {
        let mut app = fixture();
        let ctx = egui::Context::default();
        let owner = expected_owner(&app);
        // A stale close predates a committed placement; generations above the floor
        // remain valid even when the App has not observed their commit yet.
        app.bump_native_video_committed_generation(0, 8);
        assert_eq!(app.native_video_committed_generation_for(0), 8);
        assert!(
            app.handle_native_video_output_event(
                &ctx,
                0,
                0,
                NativeVideoOutputEvent::CloseFullscreen { generation: 7 },
            )
            .is_none()
        );
        assert_eq!(app.fullscreen_idx, Some(0));
        assert_eq!(expected_owner(&app), owner);
    }

    #[test]
    fn section1463_native_deferred_close_returns_owner_only_at_terminal_teardown() {
        let mut app = fixture();
        let ctx = egui::Context::default();
        let owner = expected_owner(&app);
        app.video_presentation_transition.request_transition(
            ViewerPresentation::MainWindow,
            false,
            false,
            0,
            None,
            None,
        );
        assert!(app.video_presentation_transition.is_transitioning());
        assert!(
            app.handle_native_video_key_event(&ctx, 0, key(0x1b))
                .is_none()
        );
        assert!(app.fullscreen_idx.is_some());
        assert!(app.detached_window_manager.runtime(WINDOW).is_none());
        let result = app.execute_video_presentation_transition_effects_owned(&ctx);
        assert_eq!(result.outcome, PresentationEffectsOutcome::ClosedFullscreen);
        assert_eq!(result.detached_close_owner, Some(owner));
        assert!(app.fullscreen_idx.is_none());
        assert!(
            app.execute_video_presentation_transition_effects_owned(&ctx)
                .detached_close_owner
                .is_none()
        );
    }

    #[test]
    fn section1463_source_swap_window_and_hud_close_preserve_page_list_and_return_owner() {
        for window_event in [false, true] {
            let mut app = fixture();
            let ctx = egui::Context::default();
            let owner = expected_owner(&app);
            let probe = install_swap(&mut app, false);
            let event = if window_event {
                NativeVideoOutputEvent::Window(NativeVideoWindowEvent::CloseRequested {
                    generation: 0,
                })
            } else {
                NativeVideoOutputEvent::CloseFullscreen { generation: 0 }
            };
            probe.send_event(event);
            assert_eq!(
                app.drain_native_video_source_swap_pending_events(&ctx),
                Some(owner)
            );
            assert!(app.fullscreen_idx.is_none());
            assert!(app.native_video_source_swap_pending.is_none());
            assert!(app.detached_window_manager.runtime(WINDOW).is_none());
            assert!(!app.pending_return_to_parent.is_pending());
        }
    }

    #[test]
    fn section1463_source_swap_stale_and_parked_close_return_no_owner() {
        for parked in [false, true] {
            for window_event in [false, true] {
                let mut app = fixture();
                let ctx = egui::Context::default();
                let owner = expected_owner(&app);
                let probe = install_swap(&mut app, parked);
                if !parked {
                    // During a swap the committed floor belongs to the parked output,
                    // not the player removed from fs_cache by install_swap.
                    app.native_video_source_swap_pending
                        .as_ref()
                        .unwrap()
                        .native_output
                        .bump_committed_generation(8);
                }
                let generation = if parked { 0 } else { 7 };
                let event = if window_event {
                    NativeVideoOutputEvent::Window(NativeVideoWindowEvent::CloseRequested {
                        generation,
                    })
                } else {
                    NativeVideoOutputEvent::CloseFullscreen { generation }
                };
                probe.send_event(event);
                assert!(
                    app.drain_native_video_source_swap_pending_events(&ctx)
                        .is_none()
                );
                assert_eq!(app.fullscreen_idx, Some(1));
                assert_eq!(expected_owner(&app), owner);
                assert_eq!(app.native_video_source_swap_pending.is_none(), parked);
            }
        }
    }

    #[test]
    fn section1463_egui_video_close_returns_owner_with_its_existing_page_list_landing() {
        let mut app = fixture();
        let ctx = egui::Context::default();
        let owner = expected_owner(&app);
        let VideoKeyActionResult::Accepted(action) = app.execute_video_key_action(
            &ctx,
            0,
            KeyAction::VideoCloseFullscreen,
            VideoKeyActionSurface::EguiVideo,
        ) else {
            panic!("video close rejected");
        };
        assert_eq!(action.detached_close_owner, Some(owner));
        assert!(app.fullscreen_idx.is_none());
        assert!(app.detached_window_manager.runtime(WINDOW).is_none());
        assert!(!app.pending_return_to_parent.is_pending());
        let result = app.finish_fullscreen_key_action(&ctx, 0, action);
        assert_eq!(result.detached, vec![owner]);
    }

    fn egui_close_key(
        app: &mut App,
        ctx: &egui::Context,
        fullscreen_handler: bool,
    ) -> crate::ui_fullscreen::FsKeyAction {
        app.keymap = crate::keymap::Keymap::from_ini_str("[FsVideo]\nVideoCloseFullscreen = F16\n");
        let mut action = None;
        ctx.run_pass(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::F16,
                    physical_key: Some(egui::Key::F16),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ctx| {
                let _ = app.keyboard_owner_for_pass(ctx);
                action = Some(if fullscreen_handler {
                    app.handle_fs_key_input(ctx, 0, false)
                } else {
                    app.handle_video_input(ctx, 0, None)
                });
            },
        )
        .drop_without_applying_deltas();
        action.expect("egui key collector ran")
    }

    #[test]
    fn section1463_egui_close_key_carries_owner_through_video_and_fullscreen_input_handlers() {
        use crate::app::detached_close::{MainReturnAction, MainReturnEffectsGuard};
        let _input = crate::key_input::lock_test_input();
        for fullscreen_handler in [false, true] {
            for main_return in [MainReturn::Minimize, MainReturn::Tray] {
                let mut app = fixture_for(DetachedWindowPurpose::BrowserView, main_return);
                app.settings.minimize_to_tray_on_close = true;
                let ctx = egui::Context::default();
                let owner = expected_owner(&app);
                assert!(!app.fs_music_view_active(0));
                let effects = MainReturnEffectsGuard::install();
                let action = egui_close_key(&mut app, &ctx, fullscreen_handler);
                assert_eq!(action.detached_close_owner, Some(owner));
                assert_eq!(
                    action.page_transition,
                    crate::ui_fullscreen::FsKeyPageTransition::Closed
                );
                assert!(app.fullscreen_idx.is_none());
                assert!(app.detached_window_manager.runtime(WINDOW).is_none());
                assert!(!app.pending_return_to_parent.is_pending());
                let results = app.finish_fullscreen_key_action(&ctx, 0, action);
                assert_eq!(results.detached, vec![owner]);
                assert!(
                    effects.actions().is_empty(),
                    "input must only return the value"
                );
                assert!(app.apply_detached_close_batch(
                    &ctx,
                    &results.detached,
                    "section1463_egui_close_key"
                ));
                assert_eq!(
                    effects.actions(),
                    vec![match main_return {
                        MainReturn::Tray => MainReturnAction::HideToTray,
                        _ => MainReturnAction::Minimize,
                    }]
                );
                assert!(
                    app.execute_video_presentation_transition_effects_owned(&ctx)
                        .detached_close_owner
                        .is_none()
                );
            }
        }
    }

    #[test]
    fn section1463_egui_close_key_defers_owner_to_terminal_effect_without_losing_it() {
        use crate::app::detached_close::{MainReturnAction, MainReturnEffectsGuard};
        let _input = crate::key_input::lock_test_input();
        for fullscreen_handler in [false, true] {
            let mut app = fixture();
            let ctx = egui::Context::default();
            let owner = expected_owner(&app);
            app.video_presentation_transition.request_transition(
                ViewerPresentation::MainWindow,
                false,
                false,
                0,
                None,
                None,
            );
            let effects = MainReturnEffectsGuard::install();
            let action = egui_close_key(&mut app, &ctx, fullscreen_handler);
            assert!(action.detached_close_owner.is_none());
            assert!(action.navigation_already_accepted());
            assert!(app.fullscreen_idx.is_some());
            assert!(app.detached_window_manager.runtime(WINDOW).is_none());
            let mut results = app.finish_fullscreen_key_action(&ctx, 0, action);
            assert!(results.is_empty());
            let terminal = app.execute_video_presentation_transition_effects_owned(&ctx);
            assert_eq!(
                terminal.outcome,
                PresentationEffectsOutcome::ClosedFullscreen
            );
            results.detached.extend(terminal.detached_close_owner);
            assert_eq!(results.detached, vec![owner]);
            assert!(app.fullscreen_idx.is_none());
            assert!(effects.actions().is_empty());
            assert!(app.apply_detached_close_batch(
                &ctx,
                &results.detached,
                "section1463_egui_close_key_deferred"
            ));
            assert_eq!(effects.actions(), vec![MainReturnAction::Minimize]);
            assert!(
                app.execute_video_presentation_transition_effects_owned(&ctx)
                    .detached_close_owner
                    .is_none()
            );
        }
    }

    #[test]
    fn section1463_egui_close_and_rating_in_one_batch_preserve_accepted_close_and_return() {
        use crate::app::detached_close::{MainReturnAction, MainReturnEffectsGuard};
        let _input = crate::key_input::lock_test_input();
        for transitioning in [false, true] {
            // The rating-only control proves F4 reaches a real last-member exit.
            for close_key in [false, true] {
                let mut app = fixture();
                app.items.truncate(1);
                app.thumbnails.truncate(1);
                app.image_metas.truncate(1);
                app.visible_indices = vec![0];
                app.settings.rating_filter = [false, false, false, true, false, false];
                let rating_key = app.rating_path_key(0).unwrap();
                app.rating_db.as_ref().unwrap().set(&rating_key, 3).unwrap();
                app.rating_cache.insert(0, 3);
                app.keymap =
                    crate::keymap::Keymap::from_ini_str("[FsVideo]\nVideoCloseFullscreen = F16\n");
                assert_eq!(app.get_nav_indices().as_slice(), &[0]);
                assert_eq!(app.meta_undo.undo_len(), 0);
                assert!(!app.fs_music_view_active(0));
                let owner = expected_owner(&app);
                if transitioning {
                    app.video_presentation_transition.request_transition(
                        ViewerPresentation::MainWindow,
                        false,
                        false,
                        0,
                        None,
                        None,
                    );
                }
                let ctx = egui::Context::default();
                let effects = MainReturnEffectsGuard::install();
                let mut action = None;
                let keys = if close_key {
                    vec![egui::Key::F16, egui::Key::F4]
                } else {
                    vec![egui::Key::F4]
                };
                ctx.run_pass(
                    egui::RawInput {
                        events: keys
                            .into_iter()
                            .map(|key| egui::Event::Key {
                                key,
                                physical_key: Some(key),
                                pressed: true,
                                repeat: false,
                                modifiers: egui::Modifiers::NONE,
                            })
                            .collect(),
                        ..Default::default()
                    },
                    |ctx| {
                        let _ = app.keyboard_owner_for_pass(ctx);
                        action = Some(app.handle_fs_key_input(ctx, 0, false));
                    },
                )
                .drop_without_applying_deltas();
                let action = action.expect("real fullscreen key handler ran");
                assert_eq!(
                    action.page_transition,
                    crate::ui_fullscreen::FsKeyPageTransition::Closed
                );
                assert_eq!(
                    app.rating_db.as_ref().unwrap().get(&rating_key),
                    if close_key { 3 } else { 4 },
                );
                assert!(effects.actions().is_empty());
                if !close_key {
                    assert!(
                        app.fullscreen_idx.is_none(),
                        "F4 alone must remove the final reader member"
                    );
                    assert!(action.detached_close_owner.is_none());
                    assert_eq!(app.meta_undo.undo_len(), 1);
                    continue;
                }
                assert_eq!(
                    app.meta_undo.undo_len(),
                    0,
                    "accepted close must preempt F4"
                );
                assert_eq!(
                    action.detached_close_owner,
                    (!transitioning).then_some(owner)
                );
                assert_eq!(app.fullscreen_idx.is_some(), transitioning);
                let mut results = app.finish_fullscreen_key_action(&ctx, 0, action);
                if transitioning {
                    assert!(results.is_empty());
                    let terminal = app.execute_video_presentation_transition_effects_owned(&ctx);
                    assert_eq!(
                        terminal.outcome,
                        PresentationEffectsOutcome::ClosedFullscreen
                    );
                    results.detached.extend(terminal.detached_close_owner);
                }
                assert_eq!(results.detached, vec![owner]);
                assert!(app.fullscreen_idx.is_none());
                assert!(app.detached_window_manager.runtime(WINDOW).is_none());
                assert!(!app.pending_return_to_parent.is_pending());
                assert!(effects.actions().is_empty());
                assert!(app.apply_detached_close_batch(
                    &ctx,
                    &results.detached,
                    "section1463_egui_close_rating_batch"
                ));
                assert_eq!(effects.actions(), vec![MainReturnAction::Minimize]);
                assert!(
                    app.execute_video_presentation_transition_effects_owned(&ctx)
                        .detached_close_owner
                        .is_none()
                );
            }
        }
    }

    #[test]
    fn section1463_egui_rating_after_same_frame_ring_close_keeps_the_terminal_owner() {
        use crate::app::detached_close::{MainReturnAction, MainReturnEffectsGuard};
        let _input = crate::key_input::lock_test_input();
        let mut app = fixture();
        app.items.truncate(1);
        app.thumbnails.truncate(1);
        app.image_metas.truncate(1);
        app.visible_indices = vec![0];
        app.settings.rating_filter = [false, false, false, true, false, false];
        let rating_key = app.rating_path_key(0).unwrap();
        app.rating_db.as_ref().unwrap().set(&rating_key, 3).unwrap();
        app.rating_cache.insert(0, 3);
        let owner = expected_owner(&app);
        app.video_presentation_transition.request_transition(
            ViewerPresentation::MainWindow,
            false,
            false,
            0,
            None,
            None,
        );
        let ctx = egui::Context::default();
        let effects = MainReturnEffectsGuard::install();
        let mut action = None;
        ctx.run_pass(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::F4,
                    physical_key: Some(egui::Key::F4),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ctx| {
                let _ = app.keyboard_owner_for_pass(ctx);
                let ring = app.apply_ring_action(
                    ctx,
                    crate::ring_shortcut::RingShortcutContext::VideoFullscreen,
                    crate::ring_shortcut::RingActionId::CloseFullscreen,
                    "section1463_ring_before_egui_keys",
                );
                assert!(ring.close_results.is_empty());
                assert!(
                    app.video_presentation_transition
                        .has_pending_terminal_close()
                );
                assert_eq!(app.fullscreen_idx, Some(0));
                action = Some(app.handle_fs_key_input(ctx, 0, false));
            },
        )
        .drop_without_applying_deltas();
        let action = action.expect("real key handler after ring close");
        assert_eq!(
            action.page_transition,
            crate::ui_fullscreen::FsKeyPageTransition::Closed
        );
        assert_eq!(app.rating_db.as_ref().unwrap().get(&rating_key), 3);
        assert_eq!(app.meta_undo.undo_len(), 0);
        assert!(app.finish_fullscreen_key_action(&ctx, 0, action).is_empty());
        let terminal = app.execute_video_presentation_transition_effects_owned(&ctx);
        assert_eq!(terminal.detached_close_owner, Some(owner));
        assert!(app.fullscreen_idx.is_none());
        assert!(effects.actions().is_empty());
        assert!(app.apply_detached_close_batch(
            &ctx,
            &[owner],
            "section1463_ring_before_egui_keys"
        ));
        assert_eq!(effects.actions(), vec![MainReturnAction::Minimize]);
        assert!(
            app.execute_video_presentation_transition_effects_owned(&ctx)
                .detached_close_owner
                .is_none()
        );
    }

    #[test]
    fn section1463_back_to_list_and_backspace_emit_no_return_owner() {
        for native in [false, true] {
            let mut app = fixture();
            let ctx = egui::Context::default();
            if native {
                app.keymap = crate::keymap::Keymap::from_ini_str("[FsVideo]\nFsBackToList = F16\n");
                assert!(
                    app.handle_native_video_key_event(&ctx, 0, key(0x7f))
                        .is_none()
                );
            } else {
                let result = app.handle_fs_navigation(
                    &ctx,
                    false,
                    true,
                    None,
                    None,
                    None,
                    crate::ui_fullscreen::FsPageNav::None,
                    None,
                    0,
                );
                assert!(result.is_empty());
            }
            assert!(app.fullscreen_idx.is_none());
            assert!(
                app.execute_video_presentation_transition_effects_owned(&ctx)
                    .detached_close_owner
                    .is_none()
            );
        }
    }

    #[test]
    fn section1463_source_swap_timeout_and_closed_presenter_are_not_user_returns() {
        for timeout in [false, true] {
            let mut app = fixture();
            let ctx = egui::Context::default();
            let _probe = install_swap(&mut app, false);
            let pending = app.native_video_source_swap_pending.as_mut().unwrap();
            if timeout {
                pending.deadline = std::time::Instant::now() - std::time::Duration::from_secs(1);
            } else {
                pending.native_output.mark_closed_for_test();
            }
            app.poll_native_video_source_swap_pending_after_owner_gate_with_decoder_count(
                &ctx,
                || usize::MAX,
            );
            assert!(app.fullscreen_idx.is_none());
            assert!(app.native_video_source_swap_pending.is_none());
            assert!(
                app.execute_video_presentation_transition_effects_owned(&ctx)
                    .detached_close_owner
                    .is_none()
            );
        }
    }

    #[test]
    fn section1463_native_host_preparation_failure_has_no_user_return() {
        let mut app = fixture();
        let ctx = egui::Context::default();
        // Host preparation precedes player creation. A cached player instead makes
        // this reservation obsolete and takes the already_cached discard path.
        app.fs_cache.remove(&0);
        let now = std::time::Instant::now();
        app.native_video_open_pending = Some(NativeVideoOpenPending {
            idx: 0,
            path: app.items[0].file_operation_path().unwrap().to_path_buf(),
            from_grid: false.into(),
            playback_origin: crate::video::PlaybackStartOrigin::NewSource,
            autoplay_override: None,
            ignore_resume: false,
            wait_for_detached_host: true,
            requested_at: now - std::time::Duration::from_secs(11),
            deadline: now - std::time::Duration::from_secs(1),
            input_seq: app.input_seq,
            owner_context_id: app.projected_viewer_context_id(),
            last_declined: None,
        });
        app.poll_native_video_open_pending_with_readiness(
            &ctx,
            |_| false,
            || 0,
            |_, _, _| panic!("expired host must not open"),
        );
        assert!(app.native_video_open_pending.is_none());
        assert!(app.fullscreen_idx.is_none());
        assert!(
            app.execute_video_presentation_transition_effects_owned(&ctx)
                .detached_close_owner
                .is_none()
        );
    }

    #[test]
    fn section1463_external_close_is_terminal_while_normal_close_keeps_auto_and_bookmark_return() {
        for bookmark in [false, true] {
            for external in [false, true] {
                let purpose = if external {
                    DetachedWindowPurpose::BrowserView
                } else {
                    DetachedWindowPurpose::Normal
                };
                let mut app = fixture_for(purpose, MainReturn::Minimize);
                app.settings.auto_fullscreen_zip_pdf = true;
                app.current_folder = Some(app.tmp.path().join("book.zip"));
                assert!(app.auto_open_for_current_container());
                if bookmark {
                    app.bookmark_view_state = Some(BookmarkViewState::Opening {
                        target: crate::bookmark_browser::BookmarkViewReturnTarget::Media(
                            app.items[0].file_operation_path().unwrap().to_path_buf(),
                        ),
                        grid: BookmarkViewReturnGridState {
                            row_keys: vec![(0, 1)],
                            selected_key: Some((0, 1)),
                            opened_key: Some((0, 1)),
                            scroll_offset_y: 42.0,
                        },
                    });
                }
                let owner = expected_owner(&app);
                let result = app.handle_fullscreen_close_request_owned();
                if external {
                    assert_eq!(result.outcome, FullscreenCloseRequestOutcome::ClosedNow);
                    assert_eq!(result.detached_close_owner, Some(owner));
                    assert!(app.fullscreen_idx.is_none());
                    assert!(app.detached_window_manager.runtime(WINDOW).is_none());
                    assert!(!app.pending_return_to_parent.is_pending());
                } else {
                    assert_eq!(
                        result.outcome,
                        FullscreenCloseRequestOutcome::ReturnAccepted
                    );
                    assert!(result.detached_close_owner.is_none());
                    assert_eq!(app.fullscreen_idx, Some(0));
                    let nav = app
                        .take_pending_return_to_parent_nav()
                        .expect("normal close return");
                    if bookmark {
                        assert!(matches!(nav, crate::ui_main::AddressBarNav::Bookmarks));
                    } else {
                        assert!(matches!(nav, crate::ui_main::AddressBarNav::Direct(..)));
                    }
                }
            }
        }
    }

    #[test]
    fn section1463_native_move_keeps_remapped_close_pending_until_release() {
        use crate::ring_shortcut::{
            MouseGestureBinding, MouseGestureDirection, RightDragContext, RightDragMode,
            RightDragOwner, RingActionId, RingShortcutContext,
        };
        for gesture in [false, true] {
            let mut app = fixture();
            let ctx = egui::Context::default();
            let owner = expected_owner(&app);
            app.settings.ring_shortcuts.right_drag_video = Some(if gesture {
                RightDragMode::MouseGesture
            } else {
                RightDragMode::RingShortcut
            });
            app.settings
                .ring_shortcuts
                .video
                .slots
                .fill(RingActionId::CloseFullscreen);
            app.settings.ring_shortcuts.mouse_gestures_video.bindings =
                vec![MouseGestureBinding::new(
                    vec![MouseGestureDirection::Right],
                    RingActionId::CloseFullscreen,
                )];
            if gesture {
                app.start_mouse_gesture(
                    &ctx,
                    RightDragOwner::Root,
                    RightDragContext::VideoFullscreen,
                    egui::pos2(80.0, 80.0),
                    None,
                );
            } else {
                app.start_mouse_ring_flick(
                    &ctx,
                    RightDragOwner::Root,
                    RingShortcutContext::VideoFullscreen,
                    egui::pos2(80.0, 80.0),
                    None,
                );
            }
            assert!(
                app.handle_native_video_window_event(
                    &ctx,
                    0,
                    NativeVideoWindowEvent::MouseMove(
                        crate::video::native_window::NativeVideoMouseEvent {
                            x: 240,
                            y: 80,
                            shift: false,
                            ctrl: false
                        },
                    )
                )
                .is_none()
            );
            assert_eq!(app.fullscreen_idx, Some(0));
            assert_eq!(expected_owner(&app), owner);
            let result = if gesture {
                app.update_native_mouse_gesture(
                    &ctx,
                    RightDragOwner::Root,
                    RightDragContext::VideoFullscreen,
                    egui::pos2(240.0, 80.0),
                    false,
                    true,
                )
            } else {
                app.update_native_mouse_ring_flick(
                    &ctx,
                    RightDragOwner::Root,
                    RingShortcutContext::VideoFullscreen,
                    egui::pos2(240.0, 80.0),
                    false,
                    true,
                )
            };
            assert_eq!(result.close_results.detached, vec![owner]);
            assert!(app.fullscreen_idx.is_none());
            assert!(app.detached_window_manager.runtime(WINDOW).is_none());
        }
    }

    #[test]
    fn section1463_source_swap_deferred_user_close_never_opens_a_successor_or_retires_twice() {
        let mut app = fixture();
        let ctx = egui::Context::default();
        let owner = expected_owner(&app);
        let probe = install_swap(&mut app, false);
        app.video_presentation_transition.request_transition(
            ViewerPresentation::MainWindow,
            false,
            false,
            0,
            None,
            None,
        );
        probe.send_event(NativeVideoOutputEvent::CloseFullscreen { generation: 0 });
        let (result, opens) = VideoPlayer::with_disconnected_opens_for_test(|| {
            app.poll_native_video_source_swap_pending(&ctx)
        });
        assert!(result.is_none(), "deferred close is not a completed return");
        assert!(
            opens.is_empty(),
            "the terminal owner supersedes successor preparation"
        );
        assert!(
            app.video_presentation_transition
                .has_pending_terminal_close()
        );
        assert!(app.native_video_source_swap_pending.is_some());
        assert!(app.detached_window_manager.runtime(WINDOW).is_none());
        assert!(app.close_fullscreen_to_page_list_for_user().is_none());
        let result = app.execute_video_presentation_transition_effects_owned(&ctx);
        assert_eq!(result.detached_close_owner, Some(owner));
        assert_eq!(result.outcome, PresentationEffectsOutcome::ClosedFullscreen);
        assert!(app.fullscreen_idx.is_none());
        assert!(app.native_video_source_swap_pending.is_none());
        let second = app.execute_video_presentation_transition_effects_owned(&ctx);
        assert_eq!(second.outcome, PresentationEffectsOutcome::DidNotClose);
        assert!(second.detached_close_owner.is_none());
    }
}
