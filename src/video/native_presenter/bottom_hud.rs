//! Frame-local bottom-row geometry. No stored compaction or scan layout state.

use egui::{Color32, Galley, Painter, Rect};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq)]
enum LabelKey {
    Time(bool, u64, u64),
    Position(bool, u64),
    Speed(u64),
    Track(usize),
    Db(u64),
    Norm,
    Part,
}

#[derive(Clone, Default)]
pub(super) struct TextCache {
    font_identity: Option<Arc<Galley>>,
    labels: [Option<(LabelKey, Arc<Galley>)>; 7],
    fitted_time: Option<(Arc<Galley>, egui::Vec2, Option<Arc<Galley>>)>,
    #[cfg(test)]
    pub(super) label_layouts: usize,
}

impl TextCache {
    fn label(
        &mut self,
        painter: &Painter,
        slot: usize,
        key: LabelKey,
        size: f32,
        format: impl FnOnce() -> String,
    ) -> Arc<Galley> {
        let entry = &mut self.labels[slot];
        if let Some((previous, galley)) = entry {
            if *previous == key {
                return galley.clone();
            }
        }
        let galley = painter.layout_no_wrap(
            format(),
            crate::ui_fonts::hud_text_font(size),
            Color32::PLACEHOLDER,
        );
        #[cfg(test)]
        {
            self.label_layouts += 1;
        }
        *entry = Some((key, galley.clone()));
        galley
    }

    pub(super) fn measure(
        &mut self,
        painter: &Painter,
        button: f32,
        position: f64,
        duration: f64,
        show_millis: bool,
        speed: f64,
        volume: f64,
        ordinal: Option<usize>,
        strip: bool,
    ) -> Metrics {
        // A single empty-job lookup keeps this identity alive in egui's galley cache.
        // Font/atlas resets, DPI changes and eviction replace it: never reuse stale UVs.
        // The empty job has no owned label text and allocates no String.
        let identity = painter
            .ctx()
            .fonts_mut(|fonts| fonts.layout_job(egui::text::LayoutJob::default()));
        if !self
            .font_identity
            .as_ref()
            .is_some_and(|old| Arc::ptr_eq(old, &identity))
        {
            self.labels = Default::default();
            self.fitted_time = None;
            self.font_identity = Some(identity);
        }
        let seconds = |value: f64| {
            if value.is_finite() && value >= 0.0 {
                value.round() as u64
            } else {
                0
            }
        };
        let p = if show_millis {
            crate::video_jump::playback_position_millis(position)
        } else {
            seconds(position)
        };
        let d = seconds(duration);
        let time = self.label(painter, 0, LabelKey::Time(show_millis, p, d), 14.0, || {
            format!(
                "{} / {}",
                crate::video_jump::format_playback_position(
                    position,
                    show_millis,
                    super::overlay_draw::format_overlay_time
                ),
                super::overlay_draw::format_overlay_time(duration)
            )
        });
        let short = self.label(painter, 1, LabelKey::Position(show_millis, p), 14.0, || {
            crate::video_jump::format_playback_position(
                position,
                show_millis,
                super::overlay_draw::format_overlay_time,
            )
        });
        let speed = crate::video::clock::clamp_playback_speed(speed);
        let speed = self.label(painter, 2, LabelKey::Speed(speed.to_bits()), 12.0, || {
            crate::video::clock::format_playback_speed(speed)
        });
        let track = ordinal
            .map(|n| self.label(painter, 3, LabelKey::Track(n), 12.0, || format!("音声 {n}")));
        let volume = super::overlay_draw::finite_video_volume(volume);
        let db = self.label(painter, 4, LabelKey::Db(volume.to_bits()), 13.0, || {
            super::render_core::format_video_volume_db_compact(volume)
        });
        let norm = self.label(painter, 5, LabelKey::Norm, 11.0, || "Norm".into());
        let part = self.label(painter, 6, LabelKey::Part, 11.0, || "Part".into());
        let mut metrics = Metrics::from_labels(
            button,
            time,
            short,
            Labels {
                speed,
                track,
                db,
                norm,
                part,
            },
            strip,
        );
        if show_millis {
            let widths = crate::video_jump::playback_time_widths(
                painter,
                position,
                duration,
                &super::overlay_draw::format_overlay_time(duration),
            );
            metrics.widths[Item::Time as usize] =
                Some(widths.0.max(metrics.time.size().x).max(132.0));
            metrics.short_width = widths.1.max(metrics.short.size().x);
        }
        metrics
    }

    pub(super) fn fit_time(
        &mut self,
        painter: &Painter,
        rect: Rect,
        label: &Arc<Galley>,
    ) -> Option<Arc<Galley>> {
        let size = rect.size();
        if label.size().x <= size.x
            && label.size().y <= size.y
            && size.y * 0.72 >= 14.0
            && size.x * 0.72 >= 14.0
        {
            return Some(label.clone());
        }
        if let Some((old, old_size, fitted)) = &self.fitted_time {
            if Arc::ptr_eq(old, label) && *old_size == size {
                return fitted.clone();
            }
        }
        let fitted = super::render_core::fitted_strip_text_galley(
            painter,
            label.text(),
            rect,
            14.0,
            Color32::PLACEHOLDER,
        );
        self.fitted_time = Some((label.clone(), size, fitted.clone()));
        fitted
    }
}

#[derive(Clone)]
pub(super) struct Labels {
    pub(super) speed: Arc<Galley>,
    pub(super) track: Option<Arc<Galley>>,
    pub(super) db: Arc<Galley>,
    pub(super) norm: Arc<Galley>,
    pub(super) part: Arc<Galley>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(super) enum Item {
    Replay,
    Play,
    Loop,
    AbRepeat,
    Continuous,
    Prev,
    Next,
    PrevMarker,
    NextMarker,
    PrevFrame,
    CopyFrame,
    SaveFrame,
    NextFrame,
    Time,
    Speed,
    Track,
    Mute,
    Norm,
    Part,
    Fx,
    Volume,
    Db,
    Limiter,
    More,
    Strip,
    Lock,
}

const ITEMS: [Item; 26] = [
    Item::Replay,
    Item::Play,
    Item::Loop,
    Item::AbRepeat,
    Item::Continuous,
    Item::Prev,
    Item::Next,
    Item::PrevMarker,
    Item::NextMarker,
    Item::PrevFrame,
    Item::CopyFrame,
    Item::SaveFrame,
    Item::NextFrame,
    Item::Time,
    Item::Speed,
    Item::Track,
    Item::Mute,
    Item::Norm,
    Item::Part,
    Item::Fx,
    Item::Volume,
    Item::Db,
    Item::Limiter,
    Item::More,
    Item::Strip,
    Item::Lock,
];

#[derive(Clone)]
pub(super) struct Metrics {
    widths: [Option<f32>; 26],
    time: Arc<Galley>,
    short: Arc<Galley>,
    short_width: f32,
    labels: Labels,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_millis_1354_unknown_duration_keeps_position() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let output = ctx.run_ui(Default::default(), |ui| {
            let mut cache = TextCache::default();
            for (position, expected) in [
                (83.678, "1:23.678"),
                (599.0, "9:59.000"),
                (600.0, "10:00.000"),
                (3600.0, "1:00:00.000"),
                (5025.678, "1:23:45.678"),
            ] {
                let metrics = cache.measure(
                    ui.painter(),
                    28.0,
                    position,
                    0.0,
                    true,
                    1.0,
                    1.0,
                    None,
                    true,
                );
                assert_eq!(metrics.short.text(), expected);
                assert_eq!(metrics.time.text(), format!("{expected} / 0:00"));
                assert!(metrics.widths[Item::Time as usize].unwrap() >= metrics.time.size().x);
                assert!(metrics.short_width >= metrics.short.size().x);
                let mut saw_full = false;
                let mut saw_short = false;
                for width in 100..=2000 {
                    let layout = Layout::resolve(
                        Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width as f32, 28.0)),
                        28.0,
                        metrics.clone(),
                    );
                    if let Some(rect) = layout.get(Item::Time) {
                        assert!(layout.time.size().x <= rect.width() + 0.001);
                        saw_full |= Arc::ptr_eq(&layout.time, &metrics.time);
                        saw_short |= Arc::ptr_eq(&layout.time, &metrics.short);
                    }
                }
                assert!(saw_full && saw_short);
            }
        });
        crate::egui_output::discard_headless_output(output);
    }

    #[test]
    fn time_millis_1354_cache_identity_and_long_duration_widths() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let output = ctx.run_ui(Default::default(), |ui| {
            let mut cache = TextCache::default();
            let mut measure = |position, millis| {
                cache.measure(
                    ui.painter(),
                    28.0,
                    position,
                    9296.0,
                    millis,
                    1.0,
                    1.0,
                    None,
                    true,
                )
            };
            let off = measure(83.111, false);
            let off_next = measure(83.144, false);
            assert!(Arc::ptr_eq(&off.time, &off_next.time));
            assert!(Arc::ptr_eq(&off.short, &off_next.short));
            let on = measure(83.111, true);
            assert!(!Arc::ptr_eq(&off.time, &on.time));
            assert!(!Arc::ptr_eq(&off.short, &on.short));
            let on_same_ms = measure(83.1111, true);
            assert!(Arc::ptr_eq(&on.time, &on_same_ms.time));
            let on_next = measure(83.144, true);
            assert!(!Arc::ptr_eq(&on.time, &on_next.time));
            assert!(!Arc::ptr_eq(&on.short, &on_next.short));
            let long = measure(5025.678, true);
            assert_eq!(long.time.text(), "1:23:45.678 / 2:34:56");
            assert_eq!(
                on.widths, long.widths,
                "position digits must not move controls"
            );
            assert_eq!(on.short_width, long.short_width);
            assert!(long.widths[Item::Time as usize].unwrap() >= long.time.size().x);
            let mut saw_short = false;
            for width in 100..=2000 {
                let layout = Layout::resolve(
                    Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width as f32, 28.0)),
                    28.0,
                    long.clone(),
                );
                saw_short |=
                    Arc::ptr_eq(&layout.time, &long.short) && layout.get(Item::Time).is_some();
                for (i, a) in layout.rects.iter().enumerate() {
                    if let Some(a) = a {
                        assert!(a.left() >= -0.001 && a.right() <= width as f32 + 0.001);
                        for b in layout.rects.iter().skip(i + 1).flatten() {
                            let overlap = a.intersect(*b);
                            assert!(overlap.width() <= 0.001 || overlap.height() <= 0.001);
                        }
                    }
                }
            }
            assert!(saw_short, "narrow row must retain the millis position");
        });
        crate::egui_output::discard_headless_output(output);
    }

    #[test]
    fn stem_1406_part_native_width_matches_norm_and_falls_before_it() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let output = ctx.run_ui(Default::default(), |ui| {
            let metrics = Metrics::measure(
                ui.painter(),
                28.0,
                "0:05 / 0:30".into(),
                "0:05".into(),
                "x1",
                "0.0dB",
                Some(1),
                true,
            );
            let mut part_falls_before_norm = false;
            for width in 1..=2000 {
                let layout = Layout::resolve(
                    Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width as f32, 40.0)),
                    28.0,
                    metrics.clone(),
                );
                match (layout.get(Item::Norm), layout.get(Item::Part)) {
                    (Some(norm), Some(part)) => {
                        assert!((norm.width() - part.width()).abs() < 0.001);
                        assert!(norm.right() <= part.left());
                    }
                    (Some(_), None) => part_falls_before_norm = true,
                    (None, Some(_)) => panic!("Norm fell before Part"),
                    (None, None) => {}
                }
            }
            assert!(part_falls_before_norm);
        });
        crate::egui_output::discard_headless_output(output);
    }

    #[test]
    fn native_tracks_hud_legacy_coordinates_and_monotonic_drop_order() {
        use Item::*;
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let output = ctx.run_ui(Default::default(), |root_ui| {
            egui::CentralPanel::default().show(root_ui, |ui| {
                let metrics = Metrics::measure(
                    ui.painter(),
                    28.0,
                    "0:05 / 0:30".into(),
                    "0:05".into(),
                    "x1",
                    "0.0dB",
                    Some(1),
                    true,
                );
                let wide = Layout::resolve(
                    Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(2000.0, 40.0)),
                    28.0,
                    metrics.clone(),
                );
                for (item, x) in [
                    (Replay, 10.0),
                    (Play, 46.0),
                    (Loop, 90.0),
                    (AbRepeat, 126.0),
                    (Prev, 198.0),
                    (Next, 234.0),
                    (PrevFrame, 358.0),
                    (Lock, 1962.0),
                    (Strip, 1926.0),
                ] {
                    assert_eq!(wide.get(item).unwrap().left(), x);
                }
                assert!(
                    (wide.get(Time).unwrap().left() - 1322.6
                        + metrics.widths[Part as usize].unwrap()
                        + 8.0)
                        .abs()
                        < 0.001
                );
                let order = [
                    Part, Fx, Limiter, Db, Speed, Norm, Continuous, AbRepeat, Loop, Volume,
                    PrevFrame, CopyFrame, SaveFrame, NextFrame, PrevMarker, NextMarker, Replay,
                ];
                let mut previous = [true; 26];
                let mut descending = Vec::new();
                for width in (1..=2000).rev() {
                    let layout = Layout::resolve(
                        Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width as f32, 40.0)),
                        28.0,
                        metrics.clone(),
                    );
                    let visible = layout.rects.map(|r| r.is_some());
                    let mut retained = false;
                    for item in order {
                        if visible[item as usize] {
                            retained = true;
                        } else {
                            assert!(!retained, "drop order at {width}: {item:?}");
                        }
                    }
                    for (item, (&now, &before)) in visible.iter().zip(&previous).enumerate() {
                        if item != More as usize {
                            assert!(!now || before, "reappeared on shrink at {width}");
                        }
                    }
                    previous = visible;
                    descending.push(visible);
                }
                for width in 1..=2000 {
                    let layout = Layout::resolve(
                        Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width as f32, 40.0)),
                        28.0,
                        metrics.clone(),
                    );
                    assert_eq!(layout.rects.map(|r| r.is_some()), descending[2000 - width]);
                }
            });
        });
        crate::egui_output::discard_headless_output(output);
    }

    #[test]
    fn speed_fine_1438_native_labels_keep_nominal_width_and_placement() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let output = ctx.run_ui(Default::default(), |ui| {
            let mut cache = TextCache::default();
            let mut measure = |speed| {
                cache.measure(
                    ui.painter(),
                    28.0,
                    5.0,
                    30.0,
                    false,
                    speed,
                    1.0,
                    Some(1),
                    true,
                )
            };
            let baseline = measure(1.0);
            for index in 0..crate::video::clock::PLAYBACK_SPEED_FINE_STEPS {
                let speed = crate::video::clock::playback_speed_fine_value(index);
                let metrics = measure(speed);
                assert_eq!(
                    metrics.widths[Item::Speed as usize],
                    baseline.widths[Item::Speed as usize]
                );
                for width in [360.0, 543.0, 800.0, 1093.0, 1400.0] {
                    let row = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 28.0));
                    let actual = Layout::resolve(row, 28.0, metrics.clone());
                    let expected = Layout::resolve(row, 28.0, baseline.clone());
                    assert_eq!(actual.rects, expected.rects, "{speed} at {width}");
                }
            }
        });
        crate::egui_output::discard_headless_output(output);
    }

    #[test]
    fn native_tracks_hud_measured_layout_packs_every_width_and_keeps_essentials() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let output = ctx.run_ui(Default::default(), |root_ui| {
            egui::CentralPanel::default().show(root_ui, |ui| {
                for time in ["0:05 / 0:30", "100:59:59 / 999:59:59"] {
                    for strip in [false, true] {
                        let metrics = Metrics::measure(
                            ui.painter(),
                            28.0,
                            time.into(),
                            "0:05".into(),
                            "x1",
                            "+6.0 dB",
                            Some(3),
                            strip,
                        );
                        for width in 1..=2000 {
                            let row = Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(width as f32, 28.0),
                            );
                            let layout = Layout::resolve(row, 28.0, metrics.clone());
                            for item in [
                                Item::Play,
                                Item::Prev,
                                Item::Next,
                                Item::Track,
                                Item::Mute,
                                Item::Lock,
                            ] {
                                assert!(
                                    layout.get(item).unwrap().is_positive(),
                                    "{item:?} at {width}"
                                );
                            }
                            for (i, a) in layout.rects.iter().enumerate() {
                                if let Some(a) = a {
                                    assert!(
                                        a.left() >= -0.001 && a.right() <= width as f32 + 0.001
                                    );
                                    for b in layout.rects.iter().skip(i + 1).flatten() {
                                        let intersection = a.intersect(*b);
                                        assert!(
                                            intersection.width() <= 0.001
                                                || intersection.height() <= 0.001,
                                            "overlap at {width}: {a:?} / {b:?}"
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            });
        });
        crate::egui_output::discard_headless_output(output);
    }
}

impl Metrics {
    #[cfg(test)]
    pub(super) fn measure(
        painter: &Painter,
        button: f32,
        time: String,
        short: String,
        speed: &str,
        db: &str,
        ordinal: Option<usize>,
        strip: bool,
    ) -> Self {
        let measure = |text: String, size| {
            painter.layout_no_wrap(
                text,
                crate::ui_fonts::hud_text_font(size),
                Color32::PLACEHOLDER,
            )
        };
        Self::from_labels(
            button,
            measure(time, 14.0),
            measure(short, 14.0),
            Labels {
                speed: measure(speed.into(), 12.0),
                track: ordinal.map(|n| measure(format!("音声 {n}"), 12.0)),
                norm: measure("Norm".into(), 11.0),
                part: measure("Part".into(), 11.0),
                db: measure(db.into(), 13.0),
            },
            strip,
        )
    }

    fn from_labels(
        button: f32,
        time: Arc<Galley>,
        short: Arc<Galley>,
        labels: Labels,
        strip: bool,
    ) -> Self {
        use Item::*;
        let mut widths = [Some(button); 26];
        widths[Time as usize] = Some(time.size().x.max(132.0));
        widths[Speed as usize] = Some(labels.speed.size().x.max(button * 1.55));
        widths[Track as usize] = labels.track.as_ref().map(|label| label.size().x.max(62.0));
        widths[Norm as usize] = Some(labels.norm.size().x.max(labels.part.size().x).max(button));
        widths[Part as usize] = widths[Norm as usize];
        widths[Volume as usize] = Some(144.0);
        widths[Db as usize] = Some(labels.db.size().x.max(60.0));
        widths[Limiter as usize] = Some(14.0);
        widths[More as usize] = None;
        widths[Strip as usize] = strip.then_some(button);
        let short_width = short.size().x;
        Self {
            widths,
            time,
            short,
            short_width,
            labels,
        }
    }
}

pub(super) struct Layout {
    pub(super) rects: [Option<Rect>; 26],
    pub(super) time: Arc<Galley>,
    pub(super) labels: Labels,
    pub(super) hidden: Vec<Item>,
    pub(super) full_time: Arc<Galley>,
    pub(super) nominal_widths: [Option<f32>; 26],
}

impl Layout {
    pub(super) fn get(&self, item: Item) -> Option<Rect> {
        self.rects[item as usize]
    }
    pub(super) fn navigation(&self) -> [Rect; 2] {
        [self.get(Item::Prev).unwrap(), self.get(Item::Next).unwrap()]
    }

    pub(super) fn resolve(row: Rect, button: f32, metrics: Metrics) -> Self {
        Self::resolve_reserved(row, button, metrics, false)
    }

    fn resolve_reserved(row: Rect, button: f32, metrics: Metrics, reserve_more: bool) -> Self {
        use Item::*;
        let rect = |x, width| {
            Rect::from_center_size(
                egui::pos2(x + width * 0.5, row.center().y),
                egui::vec2(width, button),
            )
        };
        // Preserve released coordinates only when the complete row fits.
        let mut rects = [None; 26];
        let mut x = row.left() + 10.0;
        for item in ITEMS.into_iter().take(13) {
            if matches!(item, Loop | PrevMarker | PrevFrame) {
                x += 8.0;
            }
            let width = metrics.widths[item as usize].unwrap();
            rects[item as usize] = Some(rect(x, width));
            x += width + 8.0;
        }
        let mut right = row.right() - 10.0;
        for item in ITEMS.into_iter().skip(13).rev() {
            if let Some(width) = metrics.widths[item as usize] {
                rects[item as usize] = Some(rect(right - width, width));
                right -= width;
                if !matches!(item, Limiter | Time) {
                    right -= 8.0;
                }
            }
        }
        if rects[Time as usize].unwrap().left() >= x {
            return Self {
                rects,
                hidden: Vec::new(),
                full_time: metrics.time.clone(),
                nominal_widths: metrics.widths,
                time: metrics.time,
                labels: metrics.labels,
            };
        }
        let padding = 10.0_f32.min(row.width().max(0.0) * 0.1);
        let available = (row.width() - padding * 2.0).max(0.0);
        let core_count = 5.0
            + f32::from(u8::from(reserve_more))
            + usize::from(metrics.widths[Track as usize].is_some()) as f32
            + usize::from(metrics.widths[Strip as usize].is_some()) as f32;
        let gap = 8.0_f32.min(available / (core_count + 1.0));
        let mut widths = metrics.widths;
        widths[More as usize] = reserve_more.then_some(button);
        let total = |widths: &[Option<f32>; 26]| {
            widths.iter().flatten().sum::<f32>()
                + gap * widths.iter().flatten().count().saturating_sub(1) as f32
        };
        let drop_order: &[&[Item]] = &[
            &[Part],
            &[Fx],
            &[Limiter],
            &[Db],
            &[Speed],
            &[Norm],
            &[Continuous],
            &[AbRepeat],
            &[Loop],
            &[Volume],
            &[PrevFrame, CopyFrame, SaveFrame, NextFrame],
            &[PrevMarker, NextMarker],
            &[Replay],
        ];
        for group in drop_order {
            if total(&widths) <= available {
                break;
            }
            for item in *group {
                widths[*item as usize] = None;
            }
        }
        let hidden_controls = drop_order
            .iter()
            .flat_map(|group| group.iter())
            .copied()
            .any(|item| {
                !matches!(item, Limiter | Db)
                    && metrics.widths[item as usize].is_some()
                    && widths[item as usize].is_none()
            });
        if !reserve_more && hidden_controls {
            return Self::resolve_reserved(row, button, metrics, true);
        }
        let full_time = metrics.time.clone();
        let mut time = metrics.time;
        if total(&widths) > available {
            widths[Time as usize] = Some(metrics.short_width);
            time = metrics.short;
        }
        if total(&widths) > available {
            widths[Time as usize] = None;
        }
        if total(&widths) > available {
            let width = (available - gap * (core_count - 1.0)).max(0.0) / core_count;
            for slot in widths.iter_mut().flatten() {
                *slot = width;
            }
        }
        rects = [None; 26];
        x = row.left() + padding;
        for item in ITEMS.into_iter().take(13) {
            if let Some(width) = widths[item as usize] {
                rects[item as usize] = Some(rect(x, width));
                x += width + gap;
            }
        }
        right = row.right() - padding;
        for item in ITEMS.into_iter().skip(13).rev() {
            if let Some(width) = widths[item as usize] {
                rects[item as usize] = Some(rect(right - width, width));
                right -= width + gap;
            }
        }
        let hidden = ITEMS
            .into_iter()
            .filter(|item| {
                metrics.widths[*item as usize].is_some()
                    && (rects[*item as usize].is_none()
                        || matches!(item, Time) && !Arc::ptr_eq(&time, &full_time))
            })
            .collect();
        Self {
            hidden,
            full_time,
            nominal_widths: metrics.widths,
            rects,
            time,
            labels: metrics.labels,
        }
    }
}

#[cfg(test)]
mod overflow_tests {
    use super::*;

    #[test]
    fn stem_1406_part_native_preserves_previous_drop_boundaries() {
        use Item::*;
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let mut failures = Vec::new();
        ctx.run_ui(Default::default(), |root| {
            for (track, strip) in [
                (None, false),
                (None, true),
                (Some(1), false),
                (Some(1), true),
            ] {
                let metrics = Metrics::measure(
                    root.painter(),
                    28.0,
                    "0:05 / 0:30".into(),
                    "0:05".into(),
                    "x1",
                    "0.0dB",
                    track,
                    strip,
                );
                let mut previous = metrics.clone();
                previous.widths[Part as usize] = None;
                previous.widths[Norm as usize] = Some(previous.labels.norm.size().x.max(28.0));
                let layout = |width: i32, metrics: Metrics| {
                    Layout::resolve(
                        Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width.max(1) as f32, 40.0),
                        ),
                        28.0,
                        metrics,
                    )
                };
                for width in 1..=2000 {
                    let old = layout(width, previous.clone());
                    let new = layout(width, metrics.clone());
                    let narrower = layout(width - 36, previous.clone());
                    for item in ITEMS {
                        if !matches!(item, Part | More)
                            && !old.hidden.contains(&item)
                            && new.hidden.contains(&item)
                        {
                            if old.get(More).is_some()
                                || new.get(More).is_none()
                                || item != Fx
                                || !narrower.hidden.contains(&item)
                            {
                                failures.push(format!(
                                    "track={track:?} strip={strip} width={width} item={item:?}"
                                ));
                            }
                        }
                    }
                }
            }
        })
        .drop_without_applying_deltas();
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn playback_overflow_more_and_reserved_width_sweep() {
        use Item::*;
        let groups: &[&[Item]] = &[
            &[Part],
            &[Fx],
            &[Limiter],
            &[Db],
            &[Speed],
            &[Norm],
            &[Continuous],
            &[AbRepeat],
            &[Loop],
            &[Volume],
            &[PrevFrame, CopyFrame, SaveFrame, NextFrame],
            &[PrevMarker, NextMarker],
            &[Replay],
        ];
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let output = ctx.run_ui(Default::default(), |root| {
            let metrics = Metrics::measure(
                root.painter(),
                28.0,
                "0:05 / 0:30".into(),
                "0:05".into(),
                "x1",
                "0.0dB",
                Some(1),
                true,
            );
            // Independent layout without More, including short/omitted time.
            let old_hidden = |width: f32| {
                let available = (width - 2.0 * 10.0_f32.min(width * 0.1)).max(0.0);
                let core = 5.0
                    + usize::from(metrics.widths[Track as usize].is_some()) as f32
                    + usize::from(metrics.widths[Strip as usize].is_some()) as f32;
                let gap = 8.0_f32.min(available / (core + 1.0));
                let mut slots = metrics.widths;
                let total = |slots: &[Option<f32>; 26]| {
                    slots.iter().flatten().sum::<f32>()
                        + gap * slots.iter().flatten().count().saturating_sub(1) as f32
                };
                for group in groups {
                    if total(&slots) <= available {
                        break;
                    }
                    for item in *group {
                        slots[*item as usize] = None;
                    }
                }
                let short = total(&slots) > available;
                if short {
                    slots[Time as usize] = Some(metrics.short_width);
                }
                if total(&slots) > available {
                    slots[Time as usize] = None;
                }
                std::array::from_fn::<_, 26, _>(|i| {
                    metrics.widths[i].is_some()
                        && (slots[i].is_none() || i == Time as usize && short)
                })
            };
            for width in 1..=2000 {
                let layout = Layout::resolve(
                    Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width as f32, 40.0)),
                    28.0,
                    metrics.clone(),
                );
                let actionable = layout
                    .hidden
                    .iter()
                    .any(|item| !matches!(item, Db | Limiter | Time));
                assert_eq!(layout.full_time.text(), "0:05 / 0:30");
                if !Arc::ptr_eq(&layout.time, &layout.full_time) {
                    assert!(layout.hidden.iter().any(|item| matches!(item, Time)));
                }
                assert_eq!(layout.get(More).is_some(), actionable, "More at {width}");
                if let Some(more) = layout.get(More) {
                    for item in ITEMS.into_iter().filter(|i| *i as usize != More as usize) {
                        if let Some(rect) = layout.get(item) {
                            assert!(
                                !more.intersect(rect).is_positive(),
                                "More overlaps {item:?} at {width}"
                            );
                        }
                    }
                }
                let actual = std::array::from_fn::<_, 26, _>(|i| {
                    layout.hidden.iter().any(|item| *item as usize == i)
                });
                // A 36pt reservation can cross several small drop groups (FX,
                // Limiter, Db). Bound the width displacement, not the group count.
                let max_shift = if layout.get(More).is_some() { 36 } else { 0 };
                assert!(
                    (0..=max_shift)
                        .any(|shift| old_hidden((width as f32 - shift as f32).max(0.0)) == actual),
                    "More exceeded 36pt reservation at {width}: {actual:?}"
                );
                // The master drop order remains Continuous, A-B, Loop.
                if layout.get(Loop).is_none() {
                    assert!(layout.get(AbRepeat).is_none());
                }
                if layout.get(AbRepeat).is_none() {
                    assert!(layout.get(Continuous).is_none());
                }
            }
        });
        crate::egui_output::discard_headless_output(output);
    }
}
