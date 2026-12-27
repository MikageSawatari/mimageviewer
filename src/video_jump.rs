// Shared by the native seek bar and music timeline overlays.
pub(crate) const BOOKMARK_MARKER_COLOR: egui::Color32 = egui::Color32::from_rgb(255, 220, 82);
pub(crate) const CHAPTER_MARKER_COLOR: egui::Color32 = egui::Color32::from_rgb(115, 210, 255);

fn finite_nonnegative(value: f64) -> f64 {
    if value.is_finite() && value >= 0.0 {
        value
    } else {
        0.0
    }
}

pub(crate) fn format_time(secs: f64) -> String {
    let total = finite_nonnegative(secs).round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

pub(crate) fn format_time_millis(secs: f64) -> String {
    let total_ms = (finite_nonnegative(secs) * 1000.0).round() as u64;
    let total_secs = total_ms / 1000;
    let ms = total_ms % 1000;
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}.{ms:03}")
    } else {
        format!("{m}:{s:02}.{ms:03}")
    }
}

// Quantize before formatting so cache identity and the visible value agree.
pub(crate) fn playback_position_millis(position: f64) -> u64 {
    (finite_nonnegative(position) * 1000.0).round() as u64
}

pub(crate) fn format_playback_position(
    position: f64,
    show_millis: bool,
    legacy: impl FnOnce(f64) -> String,
) -> String {
    if show_millis {
        format_time_millis(playback_position_millis(position) as f64 / 1000.0)
    } else {
        legacy(position)
    }
}

// Reserve the longer time shape using the widest digit of the current HUD font.
// Only two layout jobs are needed; egui reuses them while the digit counts agree.
pub(crate) fn playback_time_widths(
    painter: &egui::Painter,
    position: f64,
    duration: f64,
    duration_label: &str,
) -> (f32, f32) {
    let font = crate::ui_fonts::hud_text_font(14.0);
    let widest = painter.ctx().fonts_mut(|fonts| {
        ('0'..='9')
            .max_by(|a, b| {
                fonts
                    .glyph_width(&font, *a)
                    .total_cmp(&fonts.glyph_width(&font, *b))
            })
            .unwrap()
    });
    let replace_digits = |text: &str| {
        text.chars()
            .map(|c| if c.is_ascii_digit() { widest } else { c })
            .collect::<String>()
    };
    let short = replace_digits(&format_time_millis(
        finite_nonnegative(position).max(finite_nonnegative(duration)),
    ));
    let full = format!("{short} / {}", replace_digits(duration_label));
    let measure = |text| {
        painter
            .layout_no_wrap(text, font.clone(), egui::Color32::PLACEHOLDER)
            .size()
            .x
    };
    (measure(full), measure(short))
}

pub(crate) fn format_jump_entry_time(
    secs: f64,
    all_positions: impl IntoIterator<Item = f64>,
) -> String {
    let normalized = finite_nonnegative(secs);
    let second_key = normalized.round() as u64;
    let same_second_count = all_positions
        .into_iter()
        .filter(|other| finite_nonnegative(*other).round() as u64 == second_key)
        .take(2)
        .count();
    let has_millis = ((normalized * 1000.0).round() as u64) % 1000 != 0;
    if has_millis || same_second_count > 1 {
        format_time_millis(normalized)
    } else {
        format_time(normalized)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_millis_1354_unknown_duration_keeps_position() {
        for (position, expected) in [
            (83.678, "1:23.678"),
            (5025.678, "1:23:45.678"),
            (83.4568, "1:23.457"),
        ] {
            assert_eq!(
                format_playback_position(position, true, format_time),
                expected
            );
        }
    }

    #[test]
    fn time_millis_1354_widths_cover_positions_and_reuse_digit_shapes() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let output = ctx.run_ui(Default::default(), |ui| {
            let measure = |text: String| {
                ui.painter()
                    .layout_no_wrap(
                        text,
                        crate::ui_fonts::hud_text_font(14.0),
                        egui::Color32::PLACEHOLDER,
                    )
                    .size()
                    .x
            };
            for duration in [0.0, 30.0, 9296.0] {
                let duration_label = format_time(duration);
                for position in [71.111, 528.888, 599.0, 600.0, 3600.0, 5025.678] {
                    let (full, short) =
                        playback_time_widths(ui.painter(), position, duration, &duration_label);
                    let label = format_time_millis(position);
                    assert!(short >= measure(label.clone()));
                    assert!(full >= measure(format!("{label} / {duration_label}")));
                }
                assert_eq!(
                    playback_time_widths(ui.painter(), 71.111, duration, &duration_label),
                    playback_time_widths(ui.painter(), 528.888, duration, &duration_label),
                );
            }
        });
        crate::egui_output::discard_headless_output(output);
    }

    #[test]
    fn time_millis_1354_format_rounding_and_positions_beyond_duration() {
        for (position, _recorded_duration, expected) in [
            (0.0, 300.0, "0:00.000"),
            (59.9996, 300.0, "1:00.000"),
            (5025.678, 9296.0, "1:23:45.678"),
            (83.456, 83.456, "1:23.456"),
            (83.4568, 83.4568, "1:23.457"),
            (84.0, 83.4568, "1:24.000"),
            (-1.0, 300.0, "0:00.000"),
            (f64::NAN, 300.0, "0:00.000"),
        ] {
            assert_eq!(
                format_playback_position(position, true, format_time),
                expected
            );
        }
    }

    #[test]
    fn time_millis_1354_off_preserves_legacy_and_jump_entries() {
        for value in [0.0, 59.9996, 5025.678, -1.0, f64::NAN] {
            assert_eq!(
                format_playback_position(value, false, format_time),
                format_time(value)
            );
            // Each caller retains its own legacy rounding, even beyond duration.
            let floor = |s: f64| format!("{}", s.max(0.0).floor() as u64);
            assert_eq!(format_playback_position(value, false, floor), floor(value));
        }
        assert_eq!(format_jump_entry_time(80.0, [80.0, 80.04]), "1:20.000");
        assert_eq!(format_jump_entry_time(80.04, [80.0, 80.04]), "1:20.040");
        assert_eq!(format_jump_entry_time(600.0, [600.0]), "10:00");
    }

    #[test]
    fn time_millis_1354_wiring_and_excluded_surfaces() {
        // Source-level wiring checks complement CPU rendering tests. They do not
        // claim to exercise HWNDs, parked viewer lifecycle or native notifications.
        let fullscreen = include_str!("ui_fullscreen.rs");
        let parked = fullscreen
            .split("fn draw_parked_live_music_window(")
            .nth(1)
            .unwrap()
            .split("\n    fn ")
            .next()
            .unwrap();
        assert!(
            parked.contains("chrome.video_time_show_millis = self.settings.video_time_show_millis")
        );
        assert!(parked.contains("format_playback_position("));
        assert!(parked.contains("self.settings.video_time_show_millis,"));
        assert!(parked.contains("let duration = format_duration_mm_ss(info.duration_secs)"));
        let producer = include_str!("app/native_video.rs")
            .split("fn native_chrome_snapshot_for_generation(")
            .nth(1)
            .unwrap()
            .split("fn sync_mounted_native_chrome_policy(")
            .next()
            .unwrap();
        assert!(producer.contains("video_time_show_millis: self.settings.video_time_show_millis"));
        for source in [
            include_str!("ui_music_timeline.rs"),
            include_str!("app/duration_metadata.rs"),
            include_str!("app/transcript_display.rs"),
            include_str!("remote_ipc/video_stream.rs"),
            include_str!("remote_ipc/video_jump.rs"),
        ] {
            assert!(!source.contains("video_time_show_millis"));
            assert!(!source.contains("format_playback_position"));
        }
        let overlay = include_str!("video/native_presenter/overlay_draw.rs");
        // Tile top bar and navigation preview keep their independent formatters.
        let unchanged = overlay
            .split("fn draw_native_top_bar_tile(")
            .nth(1)
            .unwrap()
            .split("fn draw_native_vst3_panel(")
            .next()
            .unwrap();
        assert!(!unchanged.contains("format_playback_position"));
        let entries = overlay
            .split("fn format_native_jump_entry_time(")
            .nth(1)
            .unwrap()
            .split("fn format_tile_interval(")
            .next()
            .unwrap();
        assert!(entries.contains("format_jump_entry_time"));
        assert!(!entries.contains("format_playback_position"));
        let core = include_str!("video/native_presenter/render_core.rs");
        let preview = core
            .split("fn paint_native_seek_preview(")
            .nth(1)
            .unwrap()
            .split("fn set_seek_preview_target(")
            .next()
            .unwrap();
        assert!(!preview.contains("format_playback_position"));
    }

    #[test]
    fn jump_time_uses_millis_for_fractional_or_duplicate_seconds() {
        let positions = [80.0, 80.04, 597.88, 600.0];
        assert_eq!(format_jump_entry_time(positions[0], positions), "1:20.000");
        assert_eq!(format_jump_entry_time(positions[1], positions), "1:20.040");
        assert_eq!(format_jump_entry_time(positions[2], positions), "9:57.880");
        assert_eq!(format_jump_entry_time(positions[3], positions), "10:00");
    }
}
