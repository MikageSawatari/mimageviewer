//! Board-thread-wide fixed windows, including callbacks outside Driver::drive.
//! A span owns no collector borrow while USER32/COM may reenter this thread.
//! Windows are half-open one-second intervals anchored at runtime creation.
//! Record advances them using the sample's end time, independently of timer
//! delivery. A span crossing a boundary contributes its entire count/duration
//! to the interval containing its end (an exact boundary belongs to the next
//! interval). Empty intervals are skipped; the timer flushes completed windows
//! without input, and shutdown flushes the remaining partial window.
use mimageviewer_safe_log::{SafeFields, SafeValue};
#[cfg(test)]
use serde_json::Value;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Kind {
    ClipboardRead,
    CaptureAcquire,
    CaptureMenu,
    HistorySave,
    DisplayPremultiply,
    BitmapUpload,
    DeviceNew,
    ItemFlash,
    WindowCreateBatch,
    DropGetData,
    DropQueryData,
    DropReleaseMedium,
    DropPaths,
    NoticeShow,
    Surface,
    BeginDraw,
    D2dEndDraw,
    DcompEndDraw,
    Commit,
    NoticePaint,
    MemoPaint,
    MarksPaint,
    HintMeasure,
    HintPaint,
}
impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::ClipboardRead => "clipboard_read",
            Self::CaptureAcquire => "capture_acquire",
            Self::CaptureMenu => "capture_menu",
            Self::HistorySave => "history_save",
            Self::DisplayPremultiply => "display_premultiply",
            Self::BitmapUpload => "bitmap_upload",
            Self::DeviceNew => "device_new",
            Self::ItemFlash => "item_flash",
            Self::WindowCreateBatch => "window_create_batch",
            Self::DropGetData => "drop_get_data",
            Self::DropQueryData => "drop_query_data",
            Self::DropReleaseMedium => "drop_release_medium",
            Self::DropPaths => "drop_paths",
            Self::NoticeShow => "notice_show",
            Self::Surface => "surface",
            Self::BeginDraw => "begin_draw",
            Self::D2dEndDraw => "d2d_end_draw",
            Self::DcompEndDraw => "dcomp_end_draw",
            Self::Commit => "commit",
            Self::NoticePaint => "notice_paint",
            Self::MemoPaint => "memo_paint",
            Self::MarksPaint => "marks_paint",
            Self::HintMeasure => "hint_measure",
            Self::HintPaint => "hint_paint",
        }
    }
    fn aggregated(self) -> bool {
        matches!(
            self,
            Self::Surface
                | Self::BeginDraw
                | Self::D2dEndDraw
                | Self::DcompEndDraw
                | Self::Commit
                | Self::MemoPaint
                | Self::MarksPaint
                | Self::NoticePaint
                | Self::HintMeasure
                | Self::HintPaint
        )
    }
}
type Extras = Vec<(&'static str, SafeValue)>;
#[derive(Debug)]
struct Report {
    kind: &'static str,
    extras: Extras,
}
#[derive(Default)]
struct Sample {
    count: u64,
    sum: Duration,
    max: Duration,
}
struct Window {
    deadline: Duration,
    samples: BTreeMap<Kind, Sample>,
}
impl Window {
    fn advance(&mut self, ended: Duration) -> Option<BTreeMap<Kind, Sample>> {
        if ended < self.deadline {
            return None;
        }
        // Keep the original one-second grid even after a long timer delay.
        let periods = (ended - self.deadline).as_secs() + 1;
        self.deadline += Duration::from_secs(periods);
        Some(std::mem::take(&mut self.samples))
    }
}
struct Runtime {
    now: Box<dyn Fn() -> Duration>,
    output: Box<dyn Fn(Report)>,
    window: RefCell<Window>,
}
thread_local! {
    static RUNTIME: RefCell<Option<Rc<Runtime>>> = const { RefCell::new(None) };
    #[cfg(test)]
    static ENABLED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}
pub(super) fn enabled() -> bool {
    #[cfg(test)]
    if let Some(enabled) = ENABLED.with(|value| value.get()) {
        return enabled;
    }
    crate::perf::is_enabled()
}
fn runtime() -> Option<Rc<Runtime>> {
    if !enabled() {
        return None;
    }
    Some(RUNTIME.with(|slot| {
        slot.borrow_mut()
            .get_or_insert_with(|| {
                let start = Instant::now();
                Rc::new(Runtime::new(
                    Box::new(move || start.elapsed()),
                    Box::new(|report| {
                        crate::perf_event!(
                            "ref_board",
                            report.kind,
                            seq = 0,
                            SafeFields::from_pairs(report.extras)
                        );
                    }),
                ))
            })
            .clone()
    }))
}
impl Runtime {
    fn new(now: Box<dyn Fn() -> Duration>, output: Box<dyn Fn(Report)>) -> Self {
        let deadline = now() + Duration::from_secs(1);
        Self {
            now,
            output,
            window: RefCell::new(Window {
                deadline,
                samples: BTreeMap::new(),
            }),
        }
    }
    fn record(&self, kind: Kind, ended: Duration, elapsed: Duration, extras: Extras) {
        if kind.aggregated() {
            let completed = {
                let mut window = self.window.borrow_mut();
                let completed = window.advance(ended);
                let sample = window.samples.entry(kind).or_default();
                sample.count += 1;
                sample.sum += elapsed;
                sample.max = sample.max.max(elapsed);
                completed
            };
            if let Some(samples) = completed {
                self.emit_window(samples, false);
            }
        } else {
            let mut fields = vec![("ms", crate::perf_value!(elapsed.as_secs_f64() * 1000.0))];
            fields.extend(extras);
            (self.output)(Report {
                kind: kind.name(),
                extras: fields,
            });
        }
    }
    fn flush(&self, final_window: bool) {
        let now = (self.now)();
        let (completed, partial) = {
            let mut window = self.window.borrow_mut();
            let completed = window.advance(now);
            let partial = final_window.then(|| std::mem::take(&mut window.samples));
            (completed, partial)
        };
        if let Some(samples) = completed {
            self.emit_window(samples, false);
        }
        if let Some(samples) = partial {
            self.emit_window(samples, true);
        }
    }
    fn emit_window(&self, samples: BTreeMap<Kind, Sample>, final_window: bool) {
        // Output may reenter: no window/collector borrow reaches this boundary.
        if samples.is_empty() {
            return;
        }
        let stages = SafeFields::from_pairs(samples.into_iter().map(|(kind, sample)| (
            kind.name(),
            crate::perf_fields!("count": sample.count, "sum_ms": sample.sum.as_secs_f64()*1000.0, "max_ms": sample.max.as_secs_f64()*1000.0).into_safe_value(),
        )));
        (self.output)(Report {
            kind: "board_window",
            extras: vec![
                ("final", crate::perf_value!(final_window)),
                ("stages", stages.into_safe_value()),
            ],
        });
    }
}
pub(super) struct Span {
    runtime: Option<Rc<Runtime>>,
    start: Duration,
    kind: Kind,
}
impl Span {
    pub fn new(kind: Kind) -> Self {
        let runtime = runtime();
        let start = runtime.as_ref().map(|r| (r.now)()).unwrap_or_default();
        Self {
            runtime,
            start,
            kind,
        }
    }
    pub fn finish(mut self, extras: impl FnOnce() -> Extras) {
        if let Some(runtime) = self.runtime.take() {
            let ended = (runtime.now)();
            runtime.record(self.kind, ended, ended.saturating_sub(self.start), extras());
        }
    }
}
impl Drop for Span {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            let ended = (runtime.now)();
            runtime.record(self.kind, ended, ended.saturating_sub(self.start), vec![]);
        }
    }
}
pub(super) fn measure<T>(kind: Kind, work: impl FnOnce() -> T) -> T {
    let _span = Span::new(kind);
    work()
}
/// Acquisition start to the real menu display boundary, including menu setup.
pub(super) fn capture_menu_opened(started: Option<Instant>) {
    if let (Some(started), Some(runtime)) = (started, runtime()) {
        runtime.record(
            Kind::CaptureMenu,
            (runtime.now)(),
            started.elapsed(),
            vec![],
        );
    }
}
pub(super) fn tick() {
    if let Some(runtime) = runtime() {
        runtime.flush(false);
    }
}
pub(super) struct Session;
impl Session {
    pub fn start() -> Self {
        let _ = runtime();
        Self
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        let runtime = RUNTIME.with(|slot| slot.borrow_mut().take());
        if let Some(runtime) = runtime {
            runtime.flush(true);
        }
    }
}

#[cfg(test)]
pub(super) struct TestSession {
    pub clock: Rc<std::cell::Cell<Duration>>,
    output: Rc<RefCell<Vec<Report>>>,
    session: Option<Session>,
    previous: Option<Rc<Runtime>>,
    previous_enabled: Option<bool>,
}
#[cfg(test)]
impl TestSession {
    pub fn new() -> Self {
        let clock = Rc::new(std::cell::Cell::new(Duration::ZERO));
        let output = Rc::new(RefCell::new(Vec::new()));
        let now = clock.clone();
        let sink = output.clone();
        let previous = RUNTIME.with(|slot| {
            slot.replace(Some(Rc::new(Runtime::new(
                Box::new(move || now.get()),
                Box::new(move |r| sink.borrow_mut().push(r)),
            ))))
        });
        let previous_enabled = ENABLED.with(|e| e.replace(Some(true)));
        Self {
            clock,
            output,
            session: Some(Session::start()),
            previous,
            previous_enabled,
        }
    }
    pub fn events(&self) -> Vec<(&'static str, Value)> {
        self.output
            .borrow()
            .iter()
            .map(|r| {
                (
                    r.kind,
                    Value::Object(
                        r.extras
                            .iter()
                            .map(|(key, value)| (key.to_string(), value.as_value().clone()))
                            .collect(),
                    ),
                )
            })
            .collect()
    }
    pub fn finish(&mut self) {
        drop(self.session.take());
    }
}
#[cfg(test)]
impl Drop for TestSession {
    fn drop(&mut self) {
        self.finish();
        RUNTIME.with(|slot| *slot.borrow_mut() = self.previous.take());
        ENABLED.with(|e| e.set(self.previous_enabled));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    #[test]
    fn delayed_tick_separates_end_time_windows_and_charges_crossing_span_to_its_end() {
        let mut session = TestSession::new();
        let first = Span::new(Kind::BeginDraw);
        session.clock.set(Duration::from_millis(200));
        drop(first);
        session.clock.set(Duration::from_millis(800));
        let crossing = Span::new(Kind::BeginDraw);
        session.clock.set(Duration::from_millis(1200));
        crossing.finish(Vec::new);
        let events = session.events();
        assert_eq!(
            events.len(),
            1,
            "record closes the old window before a delayed timer"
        );
        assert_eq!(events[0].0, "board_window");
        assert_eq!(events[0].1["final"], false);
        assert_eq!(events[0].1["stages"]["begin_draw"]["count"], 1);
        assert_eq!(events[0].1["stages"]["begin_draw"]["sum_ms"], 200.0);
        session.clock.set(Duration::from_millis(1500));
        tick();
        assert_eq!(session.events().len(), 1, "the next window is still open");
        session.clock.set(Duration::from_secs(2));
        tick();
        let events = session.events();
        assert_eq!(events.len(), 2);
        assert_eq!(events[1].1["stages"]["begin_draw"]["count"], 1);
        assert_eq!(events[1].1["stages"]["begin_draw"]["sum_ms"], 400.0);
        assert_eq!(events[1].1["stages"]["begin_draw"]["max_ms"], 400.0);
        session.finish();
        assert_eq!(session.events().len(), 2);
    }

    #[test]
    fn exact_boundary_and_skipped_empty_windows_preserve_the_original_second_grid() {
        let session = TestSession::new();
        session.clock.set(Duration::from_millis(900));
        let boundary = Span::new(Kind::NoticePaint);
        session.clock.set(Duration::from_secs(1));
        drop(boundary);
        session.clock.set(Duration::from_millis(1500));
        tick();
        assert!(session.events().is_empty(), "end at 1s belongs to [1s, 2s)");
        session.clock.set(Duration::from_millis(4200));
        let later = Span::new(Kind::HintPaint);
        session.clock.set(Duration::from_millis(4300));
        drop(later);
        let events = session.events();
        assert_eq!(events.len(), 1, "empty windows do not emit");
        assert_eq!(events[0].1["stages"]["notice_paint"]["sum_ms"], 100.0);
        assert!(events[0].1["stages"].get("hint_paint").is_none());
        session.clock.set(Duration::from_millis(4900));
        measure(Kind::HintPaint, || ());
        session.clock.set(Duration::from_secs(5));
        tick();
        let events = session.events();
        assert_eq!(events.len(), 2, "the new deadline is 5s, not 5.3s");
        assert_eq!(events[1].1["stages"]["hint_paint"]["count"], 2);
        assert_eq!(events[1].1["stages"]["hint_paint"]["sum_ms"], 100.0);
        assert!(events[1].1["stages"].get("notice_paint").is_none());
    }

    #[test]
    fn rollover_and_timer_output_release_the_collector_before_reentrant_samples() {
        let clock = Rc::new(Cell::new(Duration::ZERO));
        let now = clock.clone();
        let output_clock = clock.clone();
        let owner = Rc::new(RefCell::new(None::<std::rc::Weak<Runtime>>));
        let reenter = owner.clone();
        let reports = Rc::new(RefCell::new(Vec::new()));
        let sink = reports.clone();
        let runtime = Rc::new(Runtime::new(
            Box::new(move || now.get()),
            Box::new(move |report| {
                let runtime = reenter.borrow().as_ref().unwrap().upgrade().unwrap();
                runtime.record(Kind::Commit, output_clock.get(), Duration::ZERO, vec![]);
                sink.borrow_mut().push(report);
            }),
        ));
        *owner.borrow_mut() = Some(Rc::downgrade(&runtime));
        clock.set(Duration::from_millis(200));
        runtime.record(
            Kind::BeginDraw,
            clock.get(),
            Duration::from_millis(100),
            vec![],
        );
        clock.set(Duration::from_millis(1200));
        runtime.record(
            Kind::BeginDraw,
            clock.get(),
            Duration::from_millis(100),
            vec![],
        );
        assert_eq!(reports.borrow().len(), 1);
        clock.set(Duration::from_millis(2500));
        runtime.flush(false);
        let reports = reports.borrow();
        assert_eq!(reports.len(), 2);
        assert_eq!(reports[1].extras[1].1.as_value()["begin_draw"]["count"], 1);
        assert_eq!(reports[1].extras[1].1.as_value()["commit"]["count"], 1);
    }

    #[test]
    fn fixed_window_combines_drives_and_external_paint_and_flushes_the_final_partial_window() {
        let clock = Rc::new(Cell::new(Duration::ZERO));
        let output = Rc::new(RefCell::new(Vec::new()));
        let now = clock.clone();
        let sink = output.clone();
        RUNTIME.with(|slot| {
            *slot.borrow_mut() = Some(Rc::new(Runtime::new(
                Box::new(move || now.get()),
                Box::new(move |r| sink.borrow_mut().push(r)),
            )))
        });
        ENABLED.with(|e| e.set(Some(true)));
        let session = Session::start();
        // Driver dispatches do not own or flush the window.
        for kind in [
            Kind::BeginDraw,
            Kind::BeginDraw,
            Kind::NoticePaint,
            Kind::HintPaint,
            Kind::HintMeasure,
        ] {
            let span = Span::new(kind);
            clock.set(clock.get() + Duration::from_millis(10));
            drop(span);
        }
        measure(Kind::Surface, || measure(Kind::HintPaint, || ()));
        tick();
        assert!(output.borrow().is_empty());
        clock.set(Duration::from_secs(1));
        tick();
        let report = output.borrow();
        assert_eq!(report.len(), 1);
        assert_eq!(report[0].kind, "board_window");
        let stages = report[0].extras[1].1.as_value();
        assert_eq!(stages["begin_draw"]["count"], 2);
        assert_eq!(stages["begin_draw"]["sum_ms"], 20.0);
        assert_eq!(stages["notice_paint"]["max_ms"], 10.0);
        assert_eq!(stages["surface"]["count"], 1);
        assert_eq!(stages["hint_paint"]["count"], 2);
        drop(report);
        drop(Span::new(Kind::Commit));
        drop(session);
        assert_eq!(output.borrow().len(), 2);
        assert_eq!(
            output.borrow()[1].extras[0].1.as_value(),
            &serde_json::Value::Bool(true)
        );
        ENABLED.with(|e| e.set(None));
    }
    #[test]
    fn disabled_spans_do_not_read_a_clock_or_construct_extras() {
        let calls = Rc::new(Cell::new(0));
        let now = calls.clone();
        let runtime = Rc::new(Runtime::new(
            Box::new(move || {
                now.set(now.get() + 1);
                Duration::ZERO
            }),
            Box::new(|_| panic!("disabled output")),
        ));
        let previous = RUNTIME.with(|slot| slot.replace(Some(runtime)));
        let previous_enabled = ENABLED.with(|e| e.replace(Some(false)));
        calls.set(0);
        Span::new(Kind::ClipboardRead).finish(|| panic!("disabled extras"));
        tick();
        assert_eq!(calls.get(), 0);
        RUNTIME.with(|slot| slot.replace(previous));
        ENABLED.with(|e| e.set(previous_enabled));
    }
    #[test]
    fn individual_kinds_emit_without_a_duration_threshold() {
        let reports = Rc::new(RefCell::new(Vec::new()));
        let sink = reports.clone();
        let runtime = Runtime::new(
            Box::new(|| Duration::ZERO),
            Box::new(move |r| sink.borrow_mut().push(r)),
        );
        for kind in [
            Kind::ClipboardRead,
            Kind::DisplayPremultiply,
            Kind::BitmapUpload,
            Kind::DeviceNew,
            Kind::WindowCreateBatch,
            Kind::DropGetData,
            Kind::DropQueryData,
            Kind::DropReleaseMedium,
            Kind::DropPaths,
            Kind::NoticeShow,
        ] {
            runtime.record(kind, Duration::ZERO, Duration::ZERO, vec![]);
        }
        assert_eq!(reports.borrow().len(), 10);
        assert_eq!(reports.borrow()[0].kind, "clipboard_read");
    }
}
