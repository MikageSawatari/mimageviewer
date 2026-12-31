//! ROOT thumbnail preview ownership. A session owns its player; cancellation never joins.
use super::App;
use crate::video::grid_preview::{
    GridPreviewPlayer, PreviewFrame, PreviewOpenState, PreviewPermit, PreviewWake,
};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

const DWELL: Duration = Duration::from_millis(300);
const LIMIT: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HoverTarget {
    pub items_generation: u64,
    pub idx: usize,
    pub path: PathBuf,
}
pub(crate) enum ListVideoPreviewInput {
    Blocked(&'static str),
    AwaitingHit(HoverTarget),
    Hovered(HoverTarget),
}
struct MotionMark {
    target: HoverTarget,
    at: Instant,
}
pub(crate) struct ShownFrame {
    pub seq: u64,
    pub media_secs: f64,
    pub duration_secs: Option<f64>,
    pub texture: egui::TextureHandle,
}

pub(crate) trait Player {
    fn snapshot(&self) -> (PreviewOpenState, u64, Option<Arc<PreviewFrame>>);
    fn counters(&self) -> (u64, u64, u64, f64);
}
impl Player for GridPreviewPlayer {
    fn snapshot(&self) -> (PreviewOpenState, u64, Option<Arc<PreviewFrame>>) {
        self.snapshot()
    }
    fn counters(&self) -> (u64, u64, u64, f64) {
        let s = self.stats();
        (s.decoded_frames, s.publications, s.reanchors, s.cpu_ms)
    }
}
enum State<P> {
    Idle,
    Dwelling(HoverTarget),
    Active(Session<P>),
}
struct Session<P> {
    target: HoverTarget,
    player: P,
    started: Instant,
    shown: Option<ShownFrame>,
    uploads: u64,
    root_start: u64,
    root_ctx: egui::Context,
    last_progress: Instant,
}
pub(crate) struct ListVideoPreviewOwner<P = GridPreviewPlayer> {
    state: State<P>,
    motion: Option<MotionMark>,
    last_service_pass: Option<u64>,
    last_upload_frame: Option<u64>,
}
impl<P> Default for ListVideoPreviewOwner<P> {
    fn default() -> Self {
        Self {
            state: State::Idle,
            motion: None,
            last_service_pass: None,
            last_upload_frame: None,
        }
    }
}
impl<P: Player> ListVideoPreviewOwner<P> {
    #[cfg(test)]
    pub(crate) fn test_state(&self) -> &'static str {
        match &self.state {
            State::Idle => "idle",
            State::Dwelling(_) => "dwelling",
            State::Active(_) => "active",
        }
    }
    #[cfg(test)]
    pub(crate) fn test_motion(&self) -> Option<(HoverTarget, Instant)> {
        self.motion.as_ref().map(|m| (m.target.clone(), m.at))
    }
    #[cfg(test)]
    pub(crate) fn test_last_service_pass(&self) -> Option<u64> {
        self.last_service_pass
    }
    pub(crate) fn cancel(&mut self, reason: &'static str) {
        if let State::Active(s) = &self.state {
            Self::progress(s, "end", Some(reason));
        }
        self.state = State::Idle;
        self.motion = None;
    }
    fn progress(s: &Session<P>, kind: &str, reason: Option<&str>) {
        if !crate::perf::is_enabled() {
            return;
        }
        let reason = if kind == "end" && s.player.snapshot().0 == PreviewOpenState::Failed {
            Some("failed")
        } else {
            reason
        };
        let roots = s.root_ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
        let (decoded, published, reanchors, cpu) = s.player.counters();
        crate::perf::event(
            "list_video_preview",
            kind,
            s.target.path.to_str(),
            0,
            &[
                ("decoded_frames", decoded.into()),
                ("publications", published.into()),
                ("texture_uploads", s.uploads.into()),
                ("root_frames", roots.saturating_sub(s.root_start).into()),
                ("reanchors", reanchors.into()),
                ("worker_cpu_ms", cpu.into()),
                ("reason", reason.into()),
                (
                    "elapsed_ms",
                    s.started
                        .elapsed()
                        .as_secs_f64()
                        .mul_add(1000.0, 0.0)
                        .into(),
                ),
            ],
        );
    }
    pub(crate) fn finish_pass(&mut self, ctx: &egui::Context) {
        if self.last_service_pass != Some(ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT)) {
            self.cancel("not_drawn");
        }
    }
    pub(crate) fn shown(
        &self,
        generation: u64,
        idx: usize,
        path: &std::path::Path,
    ) -> Option<&ShownFrame> {
        match &self.state {
            State::Active(s)
                if s.target.items_generation == generation
                    && s.target.idx == idx
                    && s.target.path == path =>
            {
                s.shown.as_ref()
            }
            _ => None,
        }
    }
    fn note_motion(&mut self, target: HoverTarget, now: Instant) {
        self.motion = Some(MotionMark { target, at: now });
    }
    fn service(
        &mut self,
        ctx: &egui::Context,
        input: ListVideoPreviewInput,
        now: Instant,
        mut spawn: impl FnMut(&HoverTarget) -> Option<P>,
    ) {
        self.last_service_pass = Some(ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT));
        let target = match input {
            ListVideoPreviewInput::Blocked(reason) => {
                self.cancel(reason);
                return;
            }
            ListVideoPreviewInput::AwaitingHit(t) => {
                let same = match &self.state {
                    State::Dwelling(old) => old == &t,
                    State::Active(s) => s.target == t,
                    State::Idle => true,
                };
                if !same {
                    if let State::Active(s) = &self.state {
                        Self::progress(s, "end", Some("other_cell"));
                    }
                    self.state = State::Idle;
                }
                if self.motion.as_ref().is_some_and(|m| m.target != t) {
                    self.motion = None;
                }
                ctx.request_repaint_after_for(Duration::from_millis(1), egui::ViewportId::ROOT);
                return;
            }
            ListVideoPreviewInput::Hovered(t) => t,
        };
        let same = match &self.state {
            State::Dwelling(t) => t == &target,
            State::Active(s) => s.target == target,
            State::Idle => false,
        };
        if !same {
            if let State::Active(s) = &self.state {
                Self::progress(s, "end", Some("other_cell"));
            }
            self.state = if self.motion.as_ref().is_some_and(|m| m.target == target) {
                State::Dwelling(target.clone())
            } else {
                State::Idle
            };
        }
        if matches!(self.state, State::Dwelling(_)) {
            let Some(mark) = self.motion.as_ref().filter(|m| m.target == target) else {
                self.state = State::Idle;
                return;
            };
            let waited = now.saturating_duration_since(mark.at);
            if waited < DWELL {
                ctx.request_repaint_after_for(DWELL - waited, egui::ViewportId::ROOT);
                return;
            }
            if let Some(player) = spawn(&target) {
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "list_video_preview",
                        "activate",
                        target.path.to_str(),
                        0,
                        &[
                            ("dwell_ms", waited.as_secs_f64().mul_add(1000.0, 0.0).into()),
                            (
                                "permit_wait_ms",
                                waited
                                    .saturating_sub(DWELL)
                                    .as_secs_f64()
                                    .mul_add(1000.0, 0.0)
                                    .into(),
                            ),
                        ],
                    );
                }

                self.state = State::Active(Session {
                    target,
                    player,
                    started: now,
                    shown: None,
                    uploads: 0,
                    root_start: ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT),
                    root_ctx: ctx.clone(),
                    last_progress: now,
                });
            }
        }
        let State::Active(s) = &mut self.state else {
            return;
        };
        let elapsed = now.saturating_duration_since(s.started);
        if elapsed >= LIMIT {
            self.cancel("limit");
            return;
        }
        ctx.request_repaint_after_for(LIMIT - elapsed, egui::ViewportId::ROOT);
        let (open, seq, frame) = s.player.snapshot();
        if let PreviewOpenState::Ready { duration_secs } = open {
            if let Some(frame) = frame.filter(|_| s.shown.as_ref().is_none_or(|f| f.seq != seq)) {
                let nr = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
                if self.last_upload_frame == Some(nr) {
                    ctx.request_repaint_after_for(Duration::from_millis(1), egui::ViewportId::ROOT);
                } else {
                    let image = egui::ColorImage::from_rgba_unmultiplied(
                        [frame.width as usize, frame.height as usize],
                        &frame.rgba,
                    );
                    if let Some(shown) = &mut s.shown {
                        shown.texture.set(image, egui::TextureOptions::LINEAR);
                        shown.seq = seq;
                        shown.media_secs = frame.media_secs;
                        shown.duration_secs = duration_secs;
                    } else {
                        s.shown = Some(ShownFrame {
                            seq,
                            media_secs: frame.media_secs,
                            duration_secs,
                            texture: ctx.load_texture(
                                "list_video_preview",
                                image,
                                egui::TextureOptions::LINEAR,
                            ),
                        });
                    }
                    self.last_upload_frame = Some(nr);
                    if crate::perf::is_enabled() {
                        s.uploads += 1;
                        crate::perf::event(
                            "list_video_preview",
                            "texture_upload",
                            s.target.path.to_str(),
                            seq,
                            &[("frame", nr.into())],
                        );
                    }
                }
            }
        }
        if crate::perf::is_enabled()
            && now.saturating_duration_since(s.last_progress) >= Duration::from_secs(3)
        {
            Self::progress(s, "progress", None);
            s.last_progress = now;
        }
    }
}

#[cfg(all(test, windows))]
impl ListVideoPreviewOwner {
    pub(crate) fn test_seed_dwell(&mut self, target: HoverTarget, at: Instant) {
        self.motion = Some(MotionMark {
            target: target.clone(),
            at,
        });
        self.state = State::Dwelling(target);
    }
    pub(crate) fn test_activate(&mut self, target: HoverTarget, at: Instant, ctx: &egui::Context) {
        self.motion = Some(MotionMark {
            target: target.clone(),
            at,
        });
        self.state = State::Active(Session {
            target,
            player: GridPreviewPlayer::test_inert(),
            started: at,
            shown: None,
            uploads: 0,
            root_start: ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT),
            root_ctx: ctx.clone(),
            last_progress: at,
        });
    }
    pub(crate) fn test_show_frame(
        &mut self,
        ctx: &egui::Context,
        media_secs: f64,
        duration_secs: Option<f64>,
    ) {
        let State::Active(session) = &mut self.state else {
            panic!("seed an active session before its frame");
        };
        session.shown = Some(ShownFrame {
            seq: 1,
            media_secs,
            duration_secs,
            texture: ctx.load_texture(
                "root-video-preview-frame",
                egui::ColorImage::filled([80, 40], egui::Color32::WHITE),
                egui::TextureOptions::LINEAR,
            ),
        });
    }
    pub(crate) fn test_target(&self) -> Option<HoverTarget> {
        match &self.state {
            State::Dwelling(t) => Some(t.clone()),
            State::Active(s) => Some(s.target.clone()),
            State::Idle => None,
        }
    }
    pub(crate) fn test_started(&self) -> Option<Instant> {
        match &self.state {
            State::Active(s) => Some(s.started),
            _ => None,
        }
    }
}

impl App {
    pub(crate) fn root_hover_eligible(&self, ctx: &egui::Context) -> bool {
        self.window_visible
            && ctx.viewport_id() == egui::ViewportId::ROOT
            && ctx.input(|i| {
                let v = i.viewport();
                v.minimized != Some(true) && v.visible() != Some(false) && v.focused == Some(true)
            })
    }
    pub(crate) fn service_list_video_preview(
        &mut self,
        ui: &egui::Ui,
        origin: egui::Pos2,
        cols: usize,
        cell: egui::Vec2,
        scrolling: bool,
        touch: bool,
        now: Instant,
    ) {
        if ui.ctx().viewport_id() != egui::ViewportId::ROOT {
            return;
        }
        let ctx = ui.ctx();
        let reason = if !self.settings.thumb_video_hover_preview {
            Some("disabled")
        } else if !self.root_hover_eligible(ctx) {
            Some("ineligible")
        } else if self.settings.grid_view_mode != crate::settings::GridViewMode::Thumbnail {
            Some("details")
        } else if ctx.any_popup_open() || self.any_dialog_open() || !self.grid_item_input_allowed()
        {
            Some("blocked")
        } else if ctx.input(|i| i.pointer.any_down() || i.pointer.any_pressed()) {
            Some("button")
        } else if self.main_drop.borrow().external_drag_active {
            Some("external_drag")
        } else if touch {
            Some("touch")
        } else if scrolling
            || [self.last_prefetch_scroll_at, self.last_scroll_event_at]
                .iter()
                .flatten()
                .any(|t| now.saturating_duration_since(*t) < DWELL)
            || ctx.input(|i| {
                i.smooth_scroll_delta != egui::Vec2::ZERO
                    || i.raw
                        .events
                        .iter()
                        .any(|e| matches!(e, egui::Event::MouseWheel { .. }))
            })
        {
            Some("scroll")
        } else {
            None
        };
        let mut input = ListVideoPreviewInput::Blocked(reason.unwrap_or("outside"));
        if reason.is_none()
            && let Some(pos) = ctx.input(|i| i.pointer.hover_pos())
        {
            let relative = pos - origin;
            if relative.x >= 0.0 && relative.y >= 0.0 && cell.x > 0.0 && cell.y > 0.0 {
                let col = (relative.x / cell.x).floor() as usize;
                let row = (relative.y / cell.y).floor() as usize;
                if col < cols
                    && let Some(&idx) = self
                        .visible_indices
                        .get(row.saturating_mul(cols).saturating_add(col))
                    && let Some(crate::grid_item::GridItem::Video(path)) = self.items.get(idx)
                {
                    let rect = egui::Rect::from_min_size(
                        origin + egui::vec2(col as f32 * cell.x, row as f32 * cell.y),
                        cell,
                    )
                    .shrink(4.0)
                    .intersect(ui.clip_rect());
                    if rect.contains(pos) {
                        let target = HoverTarget {
                            items_generation: self.items_generation,
                            idx,
                            path: path.clone(),
                        };
                        if ctx.input(|i| {
                            i.pointer.delta() != egui::Vec2::ZERO
                                || i.events
                                    .iter()
                                    .any(|e| matches!(e, egui::Event::PointerMoved(_)))
                        }) {
                            self.list_video_preview.note_motion(target.clone(), now);
                        }
                        input = match ctx.read_response(ui.scope_id().with(idx)) {
                            None => ListVideoPreviewInput::AwaitingHit(target),
                            Some(r) if r.hovered() => ListVideoPreviewInput::Hovered(target),
                            _ => ListVideoPreviewInput::Blocked("hit"),
                        };
                    }
                }
            }
        }
        let size = [
            ((cell.x - 8.0) * ctx.pixels_per_point()).round().max(1.0) as u32,
            ((cell.y - 8.0) * ctx.pixels_per_point()).round().max(1.0) as u32,
        ];
        let activity = self.idle_prepare.owner.activity_source();
        self.list_video_preview.service(ctx, input, now, |target| {
            PreviewPermit::try_acquire().map(|permit| {
                GridPreviewPlayer::spawn_with_activity(
                    target.path.clone(),
                    size,
                    PreviewWake::new(ctx),
                    permit,
                    activity.begin(crate::idle_prepare::decision::AppReason::Playback),
                )
            })
        });
    }
    pub(crate) fn list_video_preview_shown(&self, idx: usize) -> Option<&ShownFrame> {
        let crate::grid_item::GridItem::Video(path) = self.items.get(idx)? else {
            return None;
        };
        self.list_video_preview
            .shown(self.items_generation, idx, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Mutex,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    };
    struct Fake {
        seq: Arc<AtomicU64>,
        drops: Arc<AtomicUsize>,
        open: Arc<Mutex<PreviewOpenState>>,
    }
    impl Drop for Fake {
        fn drop(&mut self) {
            self.drops.fetch_add(1, Ordering::Relaxed);
        }
    }
    impl Player for Fake {
        fn snapshot(&self) -> (PreviewOpenState, u64, Option<Arc<PreviewFrame>>) {
            let seq = self.seq.load(Ordering::Relaxed);
            (
                self.open.lock().unwrap().clone(),
                seq,
                (seq > 0).then(|| {
                    Arc::new(PreviewFrame {
                        width: 1,
                        height: 1,
                        rgba: vec![255; 4],
                        media_secs: seq as f64 / 30.0,
                    })
                }),
            )
        }
        fn counters(&self) -> (u64, u64, u64, f64) {
            (0, 0, 0, 0.0)
        }
    }
    fn target(idx: usize, generation: u64) -> HoverTarget {
        HoverTarget {
            items_generation: generation,
            idx,
            path: format!("{idx}.mp4").into(),
        }
    }
    struct Rig {
        owner: ListVideoPreviewOwner<Fake>,
        ctx: egui::Context,
        now: Instant,
        seq: Arc<AtomicU64>,
        drops: Arc<AtomicUsize>,
        opens: Arc<AtomicUsize>,
        open: Arc<Mutex<PreviewOpenState>>,
        permit: bool,
    }
    impl Rig {
        fn new() -> Self {
            Self {
                owner: Default::default(),
                ctx: Default::default(),
                now: Instant::now(),
                seq: Arc::new(AtomicU64::new(1)),
                drops: Default::default(),
                opens: Default::default(),
                open: Arc::new(Mutex::new(PreviewOpenState::Ready {
                    duration_secs: Some(2.0),
                })),
                permit: true,
            }
        }
        fn service(&mut self, input: ListVideoPreviewInput) {
            let Self {
                owner,
                ctx,
                now,
                seq,
                drops,
                opens,
                open,
                permit,
            } = self;
            owner.service(ctx, input, *now, |_| {
                if !*permit {
                    return None;
                }
                opens.fetch_add(1, Ordering::Relaxed);
                Some(Fake {
                    seq: seq.clone(),
                    drops: drops.clone(),
                    open: open.clone(),
                })
            });
        }
        fn hover(&mut self, t: &HoverTarget) {
            self.service(ListVideoPreviewInput::Hovered(t.clone()));
        }
        fn motion(&mut self, t: &HoverTarget) {
            self.owner.note_motion(t.clone(), self.now);
        }
        fn advance(&mut self, ms: u64) {
            self.now += Duration::from_millis(ms);
        }
        fn start(&mut self, t: &HoverTarget) {
            self.motion(t);
            self.hover(t);
            self.advance(300);
            self.hover(t);
            assert!(matches!(self.owner.state, State::Active(_)));
        }
    }
    #[test]
    fn list_video_preview_last_motion_dwell_awaiting_and_redraw() {
        let mut r = Rig::new();
        let t = target(0, 1);
        r.hover(&t);
        assert!(matches!(r.owner.state, State::Idle));
        r.motion(&t);
        r.service(ListVideoPreviewInput::AwaitingHit(t.clone()));
        assert!(r.owner.motion.is_some());
        r.hover(&t);
        r.advance(250);
        r.motion(&t);
        r.hover(&t);
        r.advance(299);
        r.hover(&t);
        assert_eq!(r.opens.load(Ordering::Relaxed), 0);
        r.advance(1);
        r.hover(&t);
        assert_eq!(r.opens.load(Ordering::Relaxed), 1);
        r.advance(10);
        r.motion(&t);
        r.hover(&t);
        assert_eq!(r.opens.load(Ordering::Relaxed), 1);
    }
    #[test]
    fn list_video_preview_cancel_clears_motion_preserves_frame_budget() {
        for reason in [
            "outside",
            "button",
            "scroll",
            "ineligible",
            "not_drawn",
            "limit",
        ] {
            let mut r = Rig::new();
            let t = target(0, 1);
            r.start(&t);
            let budget = r.owner.last_upload_frame;
            r.service(ListVideoPreviewInput::Blocked(reason));
            assert_eq!(r.drops.load(Ordering::Relaxed), 1);
            assert!(r.owner.motion.is_none());
            assert_eq!(r.owner.last_upload_frame, budget);
            r.hover(&t);
            assert!(matches!(r.owner.state, State::Idle));
        }
    }
    #[test]
    fn list_video_preview_target_generation_and_awaiting_do_not_leak() {
        let mut r = Rig::new();
        let t = target(0, 1);
        r.start(&t);
        let u = target(0, 2);
        r.service(ListVideoPreviewInput::AwaitingHit(u.clone()));
        assert_eq!(r.drops.load(Ordering::Relaxed), 1);
        assert!(r.owner.motion.is_none());
        r.hover(&u);
        assert!(matches!(r.owner.state, State::Idle));
        r.motion(&u);
        r.hover(&u);
        r.advance(300);
        r.hover(&u);
        assert!(r.owner.shown(1, 0, &t.path).is_none());
        let other = target(1, 2);
        r.motion(&other);
        r.hover(&other);
        assert!(matches!(&r.owner.state,State::Dwelling(t) if t==&other));
    }
    #[test]
    fn list_video_preview_permit_wait_failed_no_retry_and_limit() {
        let mut r = Rig::new();
        let t = target(0, 1);
        r.permit = false;
        r.motion(&t);
        r.hover(&t);
        r.advance(300);
        r.hover(&t);
        assert!(matches!(r.owner.state, State::Dwelling(_)));
        r.permit = true;
        *r.open.lock().unwrap() = PreviewOpenState::Failed;
        r.hover(&t);
        r.hover(&t);
        assert_eq!(r.opens.load(Ordering::Relaxed), 1);
        r.advance(60_000);
        r.hover(&t);
        assert!(matches!(r.owner.state, State::Idle));
        assert!(r.owner.motion.is_none());
        r.hover(&t);
        assert_eq!(r.opens.load(Ordering::Relaxed), 1);
    }
    #[test]
    fn list_video_preview_upload_once_per_root_frame_across_sessions() {
        let mut r = Rig::new();
        let t = target(0, 1);
        r.start(&t);
        assert_eq!(r.owner.shown(1, 0, &t.path).unwrap().seq, 1);
        r.seq.store(2, Ordering::Relaxed);
        r.hover(&t);
        assert_eq!(r.owner.shown(1, 0, &t.path).unwrap().seq, 1);
        r.owner.cancel("outside");
        let u = target(1, 1);
        r.start(&u);
        assert!(r.owner.shown(1, 1, &u.path).is_none());
        r.ctx
            .run_ui(Default::default(), |_| {})
            .drop_without_applying_deltas();
        r.hover(&u);
        assert_eq!(r.owner.shown(1, 1, &u.path).unwrap().seq, 2);
    }
    #[test]
    fn list_video_preview_active_without_publications_reserves_limit() {
        let mut r = Rig::new();
        let t = target(0, 1);
        *r.open.lock().unwrap() = PreviewOpenState::Opening;
        r.start(&t);
        assert!(r.owner.shown(1, 0, &t.path).is_none());
        r.advance(59_999);
        r.hover(&t);
        assert!(matches!(r.owner.state, State::Active(_)));
        r.advance(1);
        r.hover(&t);
        assert!(matches!(r.owner.state, State::Idle));
    }
    #[test]
    fn list_video_preview_not_drawn_cancels_only_after_serviced_pass() {
        let mut r = Rig::new();
        let t = target(0, 1);
        r.start(&t);
        r.owner.finish_pass(&r.ctx);
        assert!(matches!(r.owner.state, State::Active(_)));
        r.ctx
            .run_ui(Default::default(), |_| {})
            .drop_without_applying_deltas();
        r.owner.finish_pass(&r.ctx);
        assert!(matches!(r.owner.state, State::Idle));
        assert!(r.owner.motion.is_none());
        assert_eq!(r.drops.load(Ordering::Relaxed), 1);
        r.hover(&t);
        assert!(matches!(r.owner.state, State::Idle));
    }
    #[test]
    fn list_video_preview_blocked_and_awaiting_cover_idle_and_dwelling() {
        let mut r = Rig::new();
        let t = target(0, 1);
        r.service(ListVideoPreviewInput::Blocked("outside"));
        assert_eq!(r.owner.test_state(), "idle");
        r.motion(&t);
        r.hover(&t);
        assert_eq!(r.owner.test_state(), "dwelling");
        r.service(ListVideoPreviewInput::AwaitingHit(t.clone()));
        assert_eq!(r.owner.test_state(), "dwelling");
        assert!(r.owner.motion.is_some());
        r.service(ListVideoPreviewInput::Blocked("scroll"));
        assert_eq!(r.owner.test_state(), "idle");
        assert!(r.owner.motion.is_none());
        r.motion(&t);
        r.hover(&t);
        r.service(ListVideoPreviewInput::AwaitingHit(target(1, 1)));
        assert_eq!(r.owner.test_state(), "idle");
        assert!(r.owner.motion.is_none());
    }
    #[test]
    fn list_video_preview_repaint_observer_covers_every_deadline() {
        let mut r = Rig::new();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let captured = requests.clone();
        r.ctx.set_repaint_observer(move |info| {
            captured
                .lock()
                .unwrap()
                .push((info.viewport_id, info.delay))
        });
        let take = || std::mem::take(&mut *requests.lock().unwrap());
        let root = egui::ViewportId::ROOT;
        let t = target(0, 1);
        r.motion(&t);
        r.service(ListVideoPreviewInput::AwaitingHit(t.clone()));
        assert_eq!(take(), vec![(root, Duration::from_millis(1))]);
        r.advance(100);
        r.hover(&t);
        assert_eq!(take(), vec![(root, Duration::from_millis(200))]);
        r.advance(200);
        r.hover(&t);
        assert_eq!(take(), vec![(root, LIMIT)]);
        r.advance(1234);
        r.hover(&t);
        assert_eq!(take(), vec![(root, LIMIT - Duration::from_millis(1234))]);
        r.seq.store(2, Ordering::Relaxed);
        r.hover(&t);
        assert_eq!(
            take(),
            vec![
                (root, LIMIT - Duration::from_millis(1234)),
                (root, Duration::from_millis(1))
            ]
        );
        // All four scheduling paths use nonzero ROOT delays; no incidental
        // input or worker repaint can make a removed LIMIT reservation pass.
    }
    #[test]
    fn list_video_preview_limit_is_reserved_without_frames_in_every_open_state() {
        for open in [
            PreviewOpenState::Opening,
            PreviewOpenState::Failed,
            PreviewOpenState::Ready {
                duration_secs: None,
            },
        ] {
            let mut r = Rig::new();
            r.seq.store(0, Ordering::Relaxed);
            *r.open.lock().unwrap() = open;
            let requests = Arc::new(Mutex::new(Vec::new()));
            let captured = requests.clone();
            r.ctx.set_repaint_observer(move |info| {
                captured
                    .lock()
                    .unwrap()
                    .push((info.viewport_id, info.delay))
            });
            let take = || std::mem::take(&mut *requests.lock().unwrap());
            let t = target(0, 1);
            r.motion(&t);
            r.hover(&t);
            take();
            r.advance(300);
            r.hover(&t);
            assert!(r.owner.shown(1, 0, &t.path).is_none());
            assert_eq!(take(), vec![(egui::ViewportId::ROOT, LIMIT)], "{open:?}");
            r.advance(1234);
            r.hover(&t);
            assert_eq!(
                take(),
                vec![(egui::ViewportId::ROOT, LIMIT - Duration::from_millis(1234))],
                "{open:?}"
            );
        }
    }
    #[test]
    fn list_video_preview_direct_unmarked_target_cancels_active_and_dwell() {
        for active in [false, true] {
            let mut r = Rig::new();
            let t = target(0, 1);
            if active {
                r.start(&t);
            } else {
                r.motion(&t);
                r.hover(&t);
            }
            r.hover(&target(1, 1));
            assert_eq!(r.owner.test_state(), "idle");
            assert_eq!(r.drops.load(Ordering::Relaxed), usize::from(active));
        }
    }
    #[test]
    fn list_video_preview_path_alone_switches_session_identity() {
        let mut r = Rig::new();
        let t = target(0, 1);
        r.start(&t);
        let mut changed = t.clone();
        changed.path = "replacement.mp4".into();
        r.motion(&changed);
        r.hover(&changed);
        assert_eq!(r.drops.load(Ordering::Relaxed), 1);
        assert!(matches!(&r.owner.state,State::Dwelling(t) if t==&changed));
        assert!(r.owner.shown(1, 0, &t.path).is_none());
    }
}
