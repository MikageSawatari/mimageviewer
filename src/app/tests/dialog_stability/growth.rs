//! Bounded, explicitly known opening growth; ordinary rules resume afterwards.
use super::probe::EPSILON;
pub(super) struct Growth {
    first: egui::Rect,
    pub last: egui::Rect,
    pub frames: usize,
    quiet: usize,
    quiet_rect: egui::Rect,
    maximum: f32,
    expected: f32,
}
impl Growth {
    pub fn new(first: egui::Rect, expected: f32) -> Self {
        Self {
            first,
            last: first,
            frames: 0,
            quiet: 0,
            quiet_rect: first,
            maximum: 0.0,
            expected,
        }
    }
    pub fn observe(&mut self, now: egui::Rect) -> bool {
        self.frames += 1;
        let difference = now.size() - self.quiet_rect.size();
        if difference.x.abs() <= EPSILON && difference.y.abs() <= EPSILON {
            self.quiet += 1;
        } else {
            self.quiet = 0;
            self.quiet_rect = now;
        }
        self.last = now;
        self.maximum = self.maximum.max(self.total());
        self.quiet >= 5
    }
    pub fn total(&self) -> f32 {
        self.last.height() - self.first.height()
    }
    pub fn valid(&self) -> bool {
        self.quiet >= 5
            && self.frames <= 60
            && self.total() > EPSILON
            && (self.total() - self.expected).abs() <= EPSILON
            && self.maximum <= self.expected + EPSILON
    }
}
#[test]
fn dialog_stability_growth_stops() {
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 100.0));
    let mut growth = Growth::new(rect, 20.0);
    for height in [110.0, 120.0, 120.0, 120.0, 120.0, 120.0, 120.0] {
        growth.observe(egui::Rect::from_min_size(
            rect.min,
            egui::vec2(200.0, height),
        ));
    }
    assert!(growth.valid());
}
#[test]
fn dialog_stability_growth_never_stops() {
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 100.0));
    let mut growth = Growth::new(rect, 20.0);
    for frame in 1..=60 {
        assert!(!growth.observe(rect.expand(frame as f32)));
    }
    assert!(!growth.valid());
}
#[test]
fn dialog_stability_growth_stale() {
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 100.0));
    let mut growth = Growth::new(rect, 20.0);
    for _ in 0..5 {
        growth.observe(rect);
    }
    assert!(!growth.valid());
}
#[test]
fn dialog_stability_growth_unmarked_keeps_opening_findings() {
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 100.0));
    let mut report = super::probe::Report::default();
    report.compare(
        "unmarked",
        "fixture",
        "opening",
        "window",
        rect,
        rect.expand(3.0),
        false,
        1,
        "open",
    );
    assert!(!report.findings.is_empty());
}

#[test]
fn dialog_stability_growth_total_must_match() {
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 100.0));
    for height in [119.0, 121.0] {
        let mut growth = Growth::new(rect, 20.0);
        for _ in 0..6 {
            growth.observe(egui::Rect::from_min_size(
                rect.min,
                egui::vec2(200.0, height),
            ));
        }
        assert!(!growth.valid());
    }
}
