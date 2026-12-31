//! Read-only diagnostics for the video upscale task window (§1.1130).
use mimageviewer_safe_log::SafeText;
use std::collections::VecDeque;

use eframe::egui;

macro_rules! named_enum {
    ($name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum $name { $($variant),+ }
        impl $name {
            pub(crate) fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }
        }
    };
}
named_enum!(TaskWindowEvent {
    MenuRequest => "menu_request", Opened => "opened", Closed => "closed",
    Outcome => "outcome", AfterMenu => "after_menu", AfterMenuSettled => "after_menu_settled",
    NotShown => "not_shown",
});
named_enum!(OpenCause { Menu => "Menu", Registered => "Registered", Unattributed => "Unattributed" });
named_enum!(CloseCause { CloseButton => "CloseButton" });
named_enum!(NotShownReason { FlagOff => "FlagOff" });
named_enum!(DrawClass {
    NotReturned => "NotReturned", SizingPass => "SizingPass", Collapsed => "Collapsed",
    ZeroSize => "ZeroSize", OffScreen => "OffScreen", InBounds => "InBounds",
});
named_enum!(ShowResult { NotCalled => "NotCalled", NoneReturned => "NoneReturned", Returned => "Returned" });

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct DrawFlags {
    pub returned: bool,
    pub visible: bool,
    pub sizing_pass: bool,
    pub collapsed: bool,
    pub zero_size: bool,
    pub off_screen: bool,
}

impl DrawFlags {
    pub(crate) fn class(self) -> DrawClass {
        if !self.returned {
            DrawClass::NotReturned
        } else if self.sizing_pass {
            DrawClass::SizingPass
        } else if self.collapsed {
            DrawClass::Collapsed
        } else if self.zero_size {
            DrawClass::ZeroSize
        } else if self.off_screen {
            DrawClass::OffScreen
        } else {
            DrawClass::InBounds
        }
    }

    fn fields(self) -> SafeText {
        mimageviewer_safe_log::safe_format!(
            "class={} returned={} visible={} sizing_pass={} collapsed={} zero_size={} off_screen={}",
            self.class().as_str(),
            self.returned,
            self.visible,
            self.sizing_pass,
            self.collapsed,
            self.zero_size,
            self.off_screen
        )
    }
}

pub(crate) fn line(event: TaskWindowEvent, fields: SafeText) -> SafeText {
    mimageviewer_safe_log::safe_format!(
        "[TaskWindow] window=VideoUpscaleTasks event={} {fields}",
        event.as_str()
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Screen {
    pub content_rect: egui::Rect,
    pub ppp: f32,
    pub native_ppp: Option<f32>,
    pub minimized: Option<bool>,
    pub focused: Option<bool>,
}

impl Screen {
    pub(crate) fn read(ctx: &egui::Context) -> Self {
        let (native_ppp, minimized, focused) = ctx.input(|i| {
            let v = i.viewport();
            (v.native_pixels_per_point, v.minimized, v.focused)
        });
        Self {
            content_rect: ctx.content_rect(),
            ppp: ctx.pixels_per_point(),
            native_ppp,
            minimized,
            focused,
        }
    }

    fn fields(self, prefix: &str) -> SafeText {
        let prefix = if prefix == "last_" {
            mimageviewer_safe_log::safe_format!("last_")
        } else {
            mimageviewer_safe_log::safe_format!("")
        };
        mimageviewer_safe_log::safe_format!(
            "{prefix}content_rect={} {prefix}ppp={} {prefix}native_ppp={} {prefix}minimized={} {prefix}focused={}",
            rect_field(Some(self.content_rect)),
            self.ppp,
            optional(
                self.native_ppp
                    .map(|v| mimageviewer_safe_log::safe_format!("{v}"))
            ),
            optional(
                self.minimized
                    .map(|v| mimageviewer_safe_log::safe_format!("{v}"))
            ),
            optional(
                self.focused
                    .map(|v| mimageviewer_safe_log::safe_format!("{v}"))
            )
        )
    }
}

fn optional(value: Option<SafeText>) -> SafeText {
    value.unwrap_or_else(|| mimageviewer_safe_log::safe_format!("Unknown"))
}

fn rect_field(rect: Option<egui::Rect>) -> SafeText {
    rect.map_or_else(
        || mimageviewer_safe_log::safe_format!("None"),
        |r| {
            mimageviewer_safe_log::safe_format!(
                "[{:.1},{:.1},{:.1},{:.1}]",
                r.min.x,
                r.min.y,
                r.max.x,
                r.max.y
            )
        },
    )
}

#[derive(Default)]
pub(crate) struct TaskWindowDiag {
    observed_open: bool,
    open_cause: Option<OpenCause>,
    menu_requests: VecDeque<(u64, bool)>,
    last_flags: Option<DrawFlags>,
    last_rect: Option<egui::Rect>,
    last_drawn_frame: Option<u64>,
    last_screen: Option<Screen>,
    sampled_frame: Option<u64>,
    minimized_seen: u64,
    screen_size_changes: u64,
    ppp_changes: u64,
    change_times: VecDeque<f64>,
    suppressed: u64,
}

impl TaskWindowDiag {
    pub(crate) fn record_open_cause(&mut self, cause: OpenCause) {
        self.open_cause.get_or_insert(cause);
    }

    pub(crate) fn menu_request(&mut self, frame: u64) {
        self.menu_requests.push_back((frame, false));
        self.record_open_cause(OpenCause::Menu);
    }

    pub(crate) fn enter(&mut self, open: bool) -> Option<OpenCause> {
        let cause = if open && !self.observed_open {
            self.last_flags = None;
            self.minimized_seen = 0;
            self.screen_size_changes = 0;
            self.ppp_changes = 0;
            self.sampled_frame = None;
            Some(self.open_cause.take().unwrap_or(OpenCause::Unattributed))
        } else {
            None
        };
        self.observed_open = open;
        // A request while already open must not attribute a later unrelated opening.
        self.open_cause = None;
        cause
    }

    pub(crate) fn menu_events(&mut self, frame: u64) -> Vec<TaskWindowEvent> {
        let mut events = Vec::new();
        self.menu_requests.retain_mut(|(requested, after)| {
            if !*after {
                events.push(TaskWindowEvent::AfterMenu);
                *after = true;
            }
            if frame.saturating_sub(*requested) >= 2 {
                events.push(TaskWindowEvent::AfterMenuSettled);
                false
            } else {
                true
            }
        });
        events
    }

    pub(crate) fn closed(&mut self) {
        self.observed_open = false;
    }

    pub(crate) fn observe_draw(
        &mut self,
        flags: DrawFlags,
        rect: Option<egui::Rect>,
        screen: Screen,
        frame: u64,
        egui_frame: u64,
        now: f64,
    ) -> Option<SafeText> {
        if self.sampled_frame.is_some() {
            if let Some(last) = self.last_screen {
                self.screen_size_changes +=
                    u64::from(last.content_rect.size() != screen.content_rect.size());
                self.ppp_changes += u64::from(last.ppp != screen.ppp);
            }
        }
        if self.sampled_frame != Some(egui_frame) {
            self.minimized_seen += u64::from(screen.minimized == Some(true));
            self.sampled_frame = Some(egui_frame);
        }
        self.last_screen = Some(screen);
        self.last_drawn_frame = Some(frame);
        if rect.is_some() {
            self.last_rect = rect;
        }
        let previous = self.last_flags.replace(flags);
        if previous == Some(flags) {
            return None;
        }
        while self
            .change_times
            .front()
            .is_some_and(|time| now - time >= 60.0)
        {
            self.change_times.pop_front();
        }
        if previous.is_some() {
            if self.change_times.len() >= 10 {
                self.suppressed += 1;
                return None;
            }
            self.change_times.push_back(now);
        }
        let suppressed = std::mem::take(&mut self.suppressed);
        Some(line(
            TaskWindowEvent::Outcome,
            mimageviewer_safe_log::safe_format!(
                "{} frame={frame} rect={} {} suppressed={suppressed}",
                flags.fields(),
                rect_field(rect),
                screen.fields("")
            ),
        ))
    }

    fn history_fields(&self) -> SafeText {
        let flags = self.last_flags.map_or_else(|| mimageviewer_safe_log::safe_format!("last_flags=Unknown"), |f| {
            mimageviewer_safe_log::safe_format!("last_returned={} last_visible={} last_sizing_pass={} last_collapsed={} last_zero_size={} last_off_screen={}",
                f.returned, f.visible, f.sizing_pass, f.collapsed, f.zero_size, f.off_screen)
        });
        mimageviewer_safe_log::safe_format!(
            "last_drawn_frame={} last_class={} {flags} rect={} {} minimized_seen={} screen_size_changes={} ppp_changes={}",
            optional(
                self.last_drawn_frame
                    .map(|v| mimageviewer_safe_log::safe_format!("{v}"))
            ),
            self.last_flags.map_or("Unknown", |f| f.class().as_str()),
            rect_field(self.last_rect),
            self.last_screen.map_or_else(
                || mimageviewer_safe_log::safe_format!("last_screen=Unknown"),
                |s| s.fields("last_")
            ),
            self.minimized_seen,
            self.screen_size_changes,
            self.ppp_changes
        )
    }
}

impl crate::app::App {
    pub(crate) fn video_upscale_task_window_observation(&self, ctx: &egui::Context) -> SafeText {
        let id = egui::Id::unique("video_upscale_tasks_window");
        let layer = egui::LayerId::new(egui::Order::Middle, id);
        let (area_rect, visible_last_frame, area_visible, count, rank_from_top, modal) = ctx
            .memory(|m| {
                let areas = m.areas();
                let visible_middle: Vec<_> = m
                    .layer_ids()
                    .filter(|l| {
                        l.order == egui::Order::Middle
                            && areas.is_visible(l)
                            && areas.parent_layer(*l).is_none()
                    })
                    .collect();
                let rank_from_top = visible_middle
                    .iter()
                    .rev()
                    .position(|candidate| *candidate == layer);
                (
                    m.area_rect(id),
                    areas.visible_last_frame(&layer),
                    areas.is_visible(&layer),
                    visible_middle.len(),
                    rank_from_top,
                    m.top_modal_layer(),
                )
            });
        // Never call Context from inside its memory closure.
        let center_hit = self
            .video_upscale_task_window_diag
            .last_rect
            .or(area_rect)
            .and_then(|rect| ctx.layer_id_at(rect.center()));
        let rank = rank_from_top.map_or_else(
            || mimageviewer_safe_log::safe_format!("None"),
            |rank| mimageviewer_safe_log::safe_format!("{rank}"),
        );
        mimageviewer_safe_log::safe_format!(
            "frame={} {} {} memory_area_rect={} visible_last_frame={visible_last_frame} area_visible={area_visible} rank_from_top={rank} visible_middle_count={count} top_middle_is_window={} center_hit={} center_is_window={} modal_layer={} tasks={} running={} paused={}",
            self.frame_counter,
            self.video_upscale_task_window_diag.history_fields(),
            Screen::read(ctx).fields(""),
            rect_field(area_rect),
            rank_from_top == Some(0),
            layer_field(center_hit),
            center_hit == Some(layer),
            layer_field(modal),
            self.video_upscale_queue.tasks.len(),
            self.video_upscale_running.is_some(),
            self.video_upscale_queue.paused
        )
    }

    pub(crate) fn record_video_upscale_tasks_menu_request(&mut self, ctx: &egui::Context) {
        crate::logger::write(line(
            TaskWindowEvent::MenuRequest,
            mimageviewer_safe_log::safe_format!(
                "was_open={} {}",
                self.show_video_upscale_tasks,
                self.video_upscale_task_window_observation(ctx)
            ),
        ));
        self.video_upscale_task_window_diag
            .menu_request(ctx.cumulative_frame_nr());
    }

    pub(crate) fn log_video_upscale_tasks_after_menu(
        &mut self,
        ctx: &egui::Context,
        show: ShowResult,
    ) {
        for event in self
            .video_upscale_task_window_diag
            .menu_events(ctx.cumulative_frame_nr())
        {
            crate::logger::write(line(
                event,
                mimageviewer_safe_log::safe_format!(
                    "show={} {}",
                    show.as_str(),
                    self.video_upscale_task_window_observation(ctx)
                ),
            ));
            if !self.show_video_upscale_tasks {
                crate::logger::write(line(
                    TaskWindowEvent::NotShown,
                    mimageviewer_safe_log::safe_format!(
                        "reason={}",
                        NotShownReason::FlagOff.as_str()
                    ),
                ));
            }
        }
    }
}

fn layer_field(layer: Option<egui::LayerId>) -> SafeText {
    layer.map_or_else(
        || mimageviewer_safe_log::safe_format!("None"),
        |l| {
            let order = match l.order {
                egui::Order::Background => "Background",
                egui::Order::Middle => "Middle",
                egui::Order::Foreground => "Foreground",
                egui::Order::Tooltip => "Tooltip",
                egui::Order::Debug => "Debug",
            };
            mimageviewer_safe_log::safe_format!(
                "{order}:{}",
                mimageviewer_safe_log::StableId::new(l.id.value())
            )
        },
    )
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn task_window_diag_first_open_cause_wins_within_same_pass() {
        let mut diag = TaskWindowDiag::default();
        diag.menu_request(10);
        diag.record_open_cause(OpenCause::Registered);
        let (_, lines) = crate::logger::capture_for_test(|| {
            let cause = diag.enter(true).unwrap();
            crate::logger::write(line(
                TaskWindowEvent::Opened,
                mimageviewer_safe_log::safe_format!("cause={}", cause.as_str()),
            ));
        });
        assert_eq!(
            lines,
            vec!["[TaskWindow] window=VideoUpscaleTasks event=opened cause=Menu"]
        );
        diag.record_open_cause(OpenCause::Registered);
        assert_eq!(diag.enter(true), None);
        diag.closed();
        assert_eq!(diag.enter(true), Some(OpenCause::Unattributed));
    }

    #[test]
    fn task_window_diag_layer_id_uses_all_sixteen_hex_digits() {
        let id = egui::Id::unique("task_window_diag_full_id");
        let field = layer_field(Some(egui::LayerId::new(egui::Order::Middle, id)));
        assert_eq!(
            field.as_str(),
            mimageviewer_safe_log::safe_format!("Middle:{}", format!("0x{:016x}", id.value()))
                .as_str()
        );
        assert!(field.as_str().starts_with("Middle:<s "));
        assert_eq!(layer_field(None).as_str(), "None");
    }

    fn screen() -> Screen {
        Screen {
            content_rect: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0)),
            ppp: 1.0,
            native_ppp: Some(1.0),
            minimized: Some(false),
            focused: Some(true),
        }
    }

    fn normal() -> DrawFlags {
        DrawFlags {
            returned: true,
            visible: true,
            ..Default::default()
        }
    }

    #[test]
    fn task_window_diag_classification_and_single_line_format() {
        let normal = normal();
        for (flags, class) in [
            (DrawFlags::default(), DrawClass::NotReturned),
            (
                DrawFlags {
                    visible: false,
                    sizing_pass: true,
                    collapsed: true,
                    ..normal
                },
                DrawClass::SizingPass,
            ),
            (
                DrawFlags {
                    collapsed: true,
                    zero_size: true,
                    ..normal
                },
                DrawClass::Collapsed,
            ),
            (
                DrawFlags {
                    zero_size: true,
                    off_screen: true,
                    ..normal
                },
                DrawClass::ZeroSize,
            ),
            (
                DrawFlags {
                    off_screen: true,
                    ..normal
                },
                DrawClass::OffScreen,
            ),
            (normal, DrawClass::InBounds),
        ] {
            assert_eq!(flags.class(), class);
            let (_, lines) = crate::logger::capture_for_test(|| {
                crate::logger::write(line(TaskWindowEvent::Outcome, flags.fields()));
            });
            assert_eq!(lines.len(), 1);
            assert!(
                lines[0].starts_with("[TaskWindow] window=VideoUpscaleTasks event=outcome class=")
            );
            assert!(lines[0].contains(&format!(" class={} ", class.as_str())));
            assert!(!lines[0].contains('\n'));
        }
    }

    #[test]
    fn task_window_diag_deduplicates_and_rate_limits_changes_but_reopen_is_exempt() {
        let mut diag = TaskWindowDiag::default();
        diag.enter(true);
        let rect = Some(screen().content_rect);
        let (_, lines) = crate::logger::capture_for_test(|| {
            for frame in 0..10 {
                if let Some(message) =
                    diag.observe_draw(normal(), rect, screen(), frame, frame, 0.0)
                {
                    crate::logger::write(message);
                }
            }
        });
        assert_eq!(lines.len(), 1);
        let (_, lines) = crate::logger::capture_for_test(|| {
            for frame in 10..24 {
                let flags = DrawFlags {
                    collapsed: frame % 2 == 0,
                    ..normal()
                };
                if let Some(message) = diag.observe_draw(flags, rect, screen(), frame, frame, 1.0) {
                    crate::logger::write(message);
                }
                assert_eq!(diag.last_flags, Some(flags));
                assert_eq!(diag.last_drawn_frame, Some(frame));
            }
        });
        assert_eq!(lines.len(), 10);
        assert_eq!(diag.suppressed, 4);
        diag.closed();
        diag.record_open_cause(OpenCause::Menu);
        assert_eq!(diag.enter(true), Some(OpenCause::Menu));
        let message = diag
            .observe_draw(normal(), rect, screen(), 24, 24, 1.0)
            .unwrap();
        assert!(message.as_str().contains(" suppressed=4"));
        assert!(
            diag.observe_draw(
                DrawFlags {
                    collapsed: true,
                    ..normal()
                },
                rect,
                screen(),
                25,
                25,
                2.0
            )
            .is_none()
        );
        let message = diag
            .observe_draw(normal(), rect, screen(), 26, 26, 61.0)
            .unwrap();
        assert!(message.as_str().contains(" suppressed=1"));
    }

    #[test]
    fn task_window_diag_menu_events_count_frames_not_passes_and_keep_each_request() {
        let mut diag = TaskWindowDiag::default();
        diag.menu_request(30);
        diag.menu_request(30);
        assert_eq!(diag.menu_events(30), vec![TaskWindowEvent::AfterMenu; 2]);
        assert!(diag.menu_events(30).is_empty());
        assert!(diag.menu_events(31).is_empty());
        assert_eq!(
            diag.menu_events(32),
            vec![TaskWindowEvent::AfterMenuSettled; 2]
        );
        assert!(diag.menu_events(33).is_empty());
        diag.menu_request(40);
        assert_eq!(
            diag.menu_events(42),
            vec![
                TaskWindowEvent::AfterMenu,
                TaskWindowEvent::AfterMenuSettled
            ]
        );
    }

    #[test]
    fn task_window_diag_screen_history_updates_even_when_outcomes_are_suppressed() {
        let mut diag = TaskWindowDiag::default();
        diag.enter(true);
        let first = screen();
        diag.observe_draw(normal(), None, first, 0, 0, 0.0);
        let changed = Screen {
            ppp: 2.0,
            minimized: Some(true),
            content_rect: first.content_rect.shrink(10.0),
            ..first
        };
        for frame in 1..4 {
            assert!(
                diag.observe_draw(normal(), None, changed, frame, frame, 1.0)
                    .is_none()
            );
        }
        diag.observe_draw(normal(), None, changed, 3, 3, 1.0);
        assert_eq!(diag.minimized_seen, 3);
        assert_eq!(diag.screen_size_changes, 1);
        assert_eq!(diag.ppp_changes, 1);
        assert_eq!(diag.last_screen, Some(changed));
        diag.enter(false);
        diag.enter(true);
        diag.observe_draw(normal(), None, first, 4, 4, 1.0);
        assert_eq!(diag.minimized_seen, 0);
        assert_eq!(diag.screen_size_changes, 0);
        assert_eq!(diag.ppp_changes, 0);
    }

    #[test]
    fn task_window_diag_menu_events_are_unlimited_after_outcome_budget_is_exhausted() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        app.video_upscale_task_window_diag.enter(true);
        app.video_upscale_task_window_diag.change_times = VecDeque::from(vec![0.0; 10]);
        app.video_upscale_task_window_diag.last_flags = Some(normal());
        assert!(
            app.video_upscale_task_window_diag
                .observe_draw(
                    DrawFlags {
                        collapsed: true,
                        ..normal()
                    },
                    Some(screen().content_rect),
                    screen(),
                    1,
                    1,
                    1.0,
                )
                .is_none()
        );
        let (_, lines) = crate::logger::capture_for_test(|| {
            for _ in 0..12 {
                app.record_video_upscale_tasks_menu_request(&ctx);
            }
            app.log_video_upscale_tasks_after_menu(&ctx, ShowResult::NotCalled);
            // Two egui frames pass without forcing any runtime repaint.
            for _ in 0..2 {
                let _ = crate::test_ui::headless_paint_output(
                    ctx.run_ui(egui::RawInput::default(), |_| {}),
                );
            }
            app.log_video_upscale_tasks_after_menu(&ctx, ShowResult::NotCalled);
        });
        for event in [
            TaskWindowEvent::MenuRequest,
            TaskWindowEvent::AfterMenu,
            TaskWindowEvent::AfterMenuSettled,
        ] {
            assert_eq!(
                lines
                    .iter()
                    .filter(|l| l.contains(&format!(" event={} ", event.as_str())))
                    .count(),
                12
            );
        }
        assert_eq!(
            lines
                .iter()
                .filter(|l| l.contains(" event=not_shown reason=FlagOff"))
                .count(),
            24
        );
        assert_eq!(app.video_upscale_task_window_diag.suppressed, 1);
    }
}
