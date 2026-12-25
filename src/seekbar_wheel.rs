//! Seek-row wheel input moves the OS cursor, never the playback clock.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum WheelRemainder {
    #[default]
    None,
    Speed(f32),
    Seek(f32),
}
pub(crate) fn speed_steps(r: &mut WheelRemainder, delta: f32) -> i32 {
    let old = match *r {
        WheelRemainder::Speed(v) if v.signum() == delta.signum() => v,
        _ => 0.0,
    };
    let total = old + delta;
    let steps = (total / 120.0).trunc() as i32;
    *r = WheelRemainder::Speed(total - steps as f32 * 120.0);
    steps
}
pub(crate) fn seek_pixels(
    r: &mut WheelRemainder,
    delta: f32,
    reverse: bool,
    width: u32,
    shift: bool,
    ctrl: bool,
) -> i32 {
    let width = if ctrl {
        1
    } else {
        width.clamp(1, 100) * if shift { 2 } else { 1 }
    };
    // Retain 1/120 pixel units so integer native wheel deltas accumulate exactly.
    let delta = delta * width as f32 * if reverse { -1.0 } else { 1.0 };
    let old = match *r {
        WheelRemainder::Seek(v) if v.signum() == delta.signum() => v,
        _ => 0.0,
    };
    let total = old + delta;
    let pixels = (total / 120.0).trunc() as i32;
    *r = WheelRemainder::Seek(total - pixels as f32 * 120.0);
    pixels
}
/// Physical screen pixels, with exclusive right and bottom edges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CursorBounds {
    pub left: i32,
    pub right: i32,
    pub top: i32,
    pub bottom: i32,
}
pub(crate) fn physical_bounds(
    rect: egui::Rect,
    origin: egui::Pos2,
    scale: f32,
) -> Option<CursorBounds> {
    if !rect.is_finite() || !origin.is_finite() || !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    // Match the consumer's physical-pixel / scale conversion, including f32 rounding.
    let axis = |min: f32, max: f32, origin: f32| {
        let mut first = (min * scale).ceil() as i32;
        if first as f32 / scale < min {
            first = first.saturating_add(1);
        }
        if first.saturating_sub(1) as f32 / scale >= min {
            first = first.saturating_sub(1);
        }
        let mut last = (max * scale).floor() as i32;
        if last as f32 / scale > max {
            last = last.saturating_sub(1);
        }
        if last.saturating_add(1) as f32 / scale <= max {
            last = last.saturating_add(1);
        }
        let origin = (f64::from(origin) * f64::from(scale)).round() as i32;
        (
            first.saturating_add(origin),
            last.saturating_add(1).saturating_add(origin),
        )
    };
    let (left, right) = axis(rect.left(), rect.right(), origin.x);
    let (top, bottom) = axis(rect.top(), rect.bottom(), origin.y);
    let b = CursorBounds {
        left,
        right,
        top,
        bottom,
    };
    (b.left < b.right && b.top < b.bottom).then_some(b)
}

fn move_cursor_with(
    delta: i32,
    b: CursorBounds,
    get: impl FnOnce() -> Option<(i32, i32)>,
    set: impl FnOnce(i32, i32),
) {
    let Some((x, y)) = get() else { return };
    if delta == 0 || x < b.left || x >= b.right || y < b.top || y >= b.bottom {
        return;
    }
    set(x.saturating_add(delta).clamp(b.left, b.right - 1), y);
}
/// The replaceable boundary for this operation's GetCursorPos / SetCursorPos.
pub(crate) fn move_cursor(delta: i32, bounds: CursorBounds) {
    #[cfg(all(windows, not(test)))]
    {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1, VK_XBUTTON2,
        };
        if [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2]
            .into_iter()
            .any(|key| unsafe { GetAsyncKeyState(i32::from(key.0)) } < 0)
        {
            return;
        }
    }
    #[cfg(all(windows, not(test)))]
    move_cursor_with(
        delta,
        bounds,
        || {
            let mut point = windows::Win32::Foundation::POINT::default();
            match unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut point) } {
                Ok(()) => Some((point.x, point.y)),
                Err(error) => {
                    crate::logger::log(&format!("seekbar wheel: GetCursorPos failed: {error}"));
                    None
                }
            }
        },
        |x, y| {
            if let Err(error) =
                unsafe { windows::Win32::UI::WindowsAndMessaging::SetCursorPos(x, y) }
            {
                crate::logger::log(&format!("seekbar wheel: SetCursorPos failed: {error}"));
            }
        },
    );
    #[cfg(test)]
    move_cursor_with(
        delta,
        bounds,
        || TEST_CURSOR.with(|cursor| cursor.borrow().as_ref().map(|c| c.0)),
        |x, y| {
            TEST_CURSOR.with(|cursor| {
                if let Some((position, moves)) = cursor.borrow_mut().as_mut() {
                    *position = (x, y);
                    moves.push((x, y));
                }
            })
        },
    );
    #[cfg(all(not(windows), not(test)))]
    let _ = (delta, bounds);
}
#[cfg(test)]
thread_local! {
    static TEST_CURSOR: std::cell::RefCell<Option<((i32, i32), Vec<(i32, i32)>)>> = const { std::cell::RefCell::new(None) };
}
#[cfg(test)]
pub(crate) fn with_test_cursor<T>(
    start: (i32, i32),
    f: impl FnOnce() -> T,
) -> (T, Vec<(i32, i32)>) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_CURSOR.with(|c| *c.borrow_mut() = None);
        }
    }
    TEST_CURSOR.with(|c| {
        assert!(c.borrow().is_none());
        *c.borrow_mut() = Some((start, Vec::new()));
    });
    let _reset = Reset;
    let result = f();
    let moves = TEST_CURSOR.with(|c| c.borrow_mut().take().unwrap().1);
    (result, moves)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn seekbar_wheel_1263_amount_modifiers_reversal_and_ownership() {
        for (shift, ctrl, expected) in [
            (false, false, 5),
            (true, false, 10),
            (false, true, 1),
            (true, true, 1),
        ] {
            for reverse in [false, true] {
                let mut r = WheelRemainder::None;
                assert_eq!(
                    seek_pixels(&mut r, 120.0, reverse, 5, shift, ctrl),
                    if reverse { -expected } else { expected }
                );
            }
        }
        let mut r = WheelRemainder::None;
        assert_eq!(seek_pixels(&mut r, 12.0, false, 5, false, false), 0);
        assert_eq!(seek_pixels(&mut r, 12.0, false, 5, false, false), 1);
        assert_eq!(seek_pixels(&mut r, 12.0, false, 5, false, false), 0);
        assert_eq!(seek_pixels(&mut r, -12.0, false, 5, false, false), 0);
        assert_eq!(speed_steps(&mut r, 90.0), 0);
        assert_eq!(seek_pixels(&mut r, 12.0, false, 5, false, false), 0);
        r = WheelRemainder::None;
        assert_eq!(seek_pixels(&mut r, 12.0, false, 5, false, false), 0);
        assert_eq!(seek_pixels(&mut r, 120.0, false, 0, false, false), 1);
        assert_eq!(
            seek_pixels(&mut r, 120.0, false, u32::MAX, true, false),
            200
        );
    }
    #[test]
    fn seekbar_wheel_1263_fine_native_deltas_do_not_lose_pixels() {
        for (delta, count, ctrl, expected) in [(10.0, 12, true, 1), (2.0, 60, false, 5)] {
            for reverse in [false, true] {
                let mut r = WheelRemainder::None;
                let mut total = 0;
                for _ in 0..count {
                    total += seek_pixels(&mut r, delta, reverse, 5, false, ctrl);
                }
                assert_eq!(total, if reverse { -expected } else { expected });
                assert_eq!(r, WheelRemainder::Seek(0.0));
            }
        }
    }
    #[test]
    fn seekbar_wheel_1263_inclusive_integer_right_bottom_accept_inward_motion() {
        let rect = egui::Rect::from_min_max(egui::pos2(-101.0, -21.0), egui::pos2(0.0, 1.0));
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let b = physical_bounds(rect, egui::Pos2::ZERO, scale).unwrap();
            let (_, moves) = with_test_cursor((0, b.bottom - 1), || move_cursor(-5, b));
            assert_eq!(moves, vec![(-5, b.bottom - 1)]);
            assert!(rect.contains(egui::pos2(
                moves[0].0 as f32 / scale,
                moves[0].1 as f32 / scale
            )));
        }
    }
    #[test]
    fn seekbar_wheel_1263_fractional_dpi_round_trip_keeps_endpoint_owned() {
        for width in [1281.0, 1537.0, 1921.0] {
            for scale in [1.0, 1.25, 1.5, 2.0] {
                let rect = egui::Rect::from_min_max(
                    egui::pos2(10.0, 20.0),
                    egui::pos2(width / scale - 10.0, 42.0),
                );
                let b = physical_bounds(rect, egui::Pos2::ZERO, scale).unwrap();
                for x in [b.left, b.right - 1] {
                    assert!(rect.contains(egui::pos2(x as f32 / scale, b.top as f32 / scale)));
                }
                assert!((b.right as f32 / scale) > rect.right());
            }
        }
    }
    #[test]
    fn seekbar_wheel_1263_physical_edges_and_live_cursor_accumulation() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let rect = egui::Rect::from_min_size(egui::pos2(0.3, 2.3), egui::vec2(101.0, 19.0));
            let origin = egui::pos2(-900.0, -400.0);
            let b = physical_bounds(rect, origin, scale).unwrap();
            let (_, moves) = with_test_cursor((b.left, b.top), || {
                move_cursor(5, b);
                move_cursor(5, b);
                move_cursor(i32::MAX, b);
                move_cursor(5, b);
                move_cursor(i32::MIN, b);
            });
            assert_eq!(moves[1].0, b.left + 10);
            assert_eq!(moves[2].0, b.right - 1);
            assert_eq!(moves[3].0, b.right - 1);
            assert_eq!(moves[4].0, b.left);
            for (x, y) in moves {
                assert!(rect.contains(egui::pos2(
                    x as f32 / scale - origin.x,
                    y as f32 / scale - origin.y
                )));
            }
            let (_, moves) = with_test_cursor((b.right, b.top), || move_cursor(-5, b));
            assert!(moves.is_empty());
        }
    }
}
