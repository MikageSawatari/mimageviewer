//! OS metric seam -> production driver/reducer -> real drawing batch projection.
use super::*;
use crate::ref_board::{geometry::GripMetrics, item_input, render_plan};

struct GripScreens {
    dpi: Rc<Cell<u32>>,
}

struct StandardGripScreens(u32);
impl ScreenSource for StandardGripScreens {
    fn monitors(&mut self) -> Result<Vec<Monitor>, String> {
        Ok(vec![Monitor {
            dpi: self.0,
            ..primary()
        }])
    }
    fn cursor_monitor(&mut self) -> Result<Monitor, String> {
        Ok(self.monitors()?.remove(0))
    }
}

fn standard_fixture(dpi: u32, scale: f64, crop: NormRect) -> Fixture {
    let f = Fixture::with_placement_and_screens(
        Placement {
            x: 100,
            y: 100,
            scale,
            monitor_device: primary().device,
            monitor_work_rect: primary().work_rect,
            dpi,
        },
        Box::new(StandardGripScreens(dpi)),
    );
    f.command(Command::SetView {
        item: f.item,
        view: ItemView {
            crop,
            ..Default::default()
        },
    });
    f.settle();
    f
}

#[test]
fn capped_c_editor_far_handle_starts_resize_only_right_or_bottom() {
    for (dpi, extent) in [(96, 18), (144, 36)] {
        for right in [true, false] {
            let f = standard_fixture(
                dpi,
                f64::from(extent) / 20.0,
                NormRect {
                    right: 0.25,
                    bottom: 0.5,
                    ..Default::default()
                },
            );
            f.command(Command::StartCrop(f.item));
            f.settle();
            let Gesture::Cropping { edit, .. } = f.gesture() else {
                panic!("crop editor")
            };
            let frame = geometry::crop_frame(&edit.session, edit.crop).unwrap();
            assert_eq!(
                (frame.width, frame.height),
                (f64::from(extent), f64::from(extent))
            );
            let handle =
                render_plan::crop_handles(frame, last_frame(&f).grips)[if right { 3 } else { 5 }];
            let point = Point {
                x: if right {
                    handle.x.ceil()
                } else {
                    (handle.x + handle.width / 2.0).floor()
                },
                y: if right {
                    (handle.y + handle.height / 2.0).floor()
                } else {
                    handle.y.ceil()
                },
            };
            if extent == 18 {
                assert_eq!(
                    (point.x - frame.x, point.y - frame.y),
                    if right { (12.0, 9.0) } else { (9.0, 12.0) }
                );
            }
            assert_eq!(
                f.driver.cursor_for(f.item, point),
                if right {
                    CursorKind::Horizontal
                } else {
                    CursorKind::Vertical
                }
            );
            translated_pointer(&f, item_input::LEFT_DOWN, point, false);
            f.settle();
            let Gesture::Cropping {
                drag: Some(drag), ..
            } = f.gesture()
            else {
                panic!("crop drag")
            };
            assert_eq!(
                drag.hit,
                geometry::Hit::Edge {
                    left: false,
                    right,
                    top: false,
                    bottom: !right
                }
            );
            let moved = Point {
                x: point.x + if right { 1.0 } else { 0.0 },
                y: point.y + if right { 0.0 } else { 1.0 },
            };
            translated_pointer(&f, item_input::MOUSE_MOVE, moved, false);
            let Gesture::Cropping { edit: changed, .. } = f.gesture() else {
                panic!("crop editor")
            };
            assert_eq!(changed.crop.left, edit.crop.left);
            assert_eq!(changed.crop.top, edit.crop.top);
            if right {
                assert!(changed.crop.right > edit.crop.right);
                assert_eq!(changed.crop.bottom, edit.crop.bottom);
            } else {
                assert!(changed.crop.bottom > edit.crop.bottom);
                assert_eq!(changed.crop.right, edit.crop.right);
            }
            translated_pointer(&f, item_input::LEFT_UP, moved, false);
            f.key(ItemKey::Escape, false);
            f.settle();
        }
    }
}

#[test]
fn small_items_start_moving_from_integer_pixels_at_96_and_144_dpi() {
    for (dpi, extent) in [(96, 17), (144, 25)] {
        let f = standard_fixture(
            dpi,
            f64::from(extent) / 40.0,
            NormRect {
                right: 0.5,
                ..Default::default()
            },
        );
        let original = f.shown().window;
        assert_eq!(
            (original.rect.width, original.rect.height),
            (f64::from(extent), f64::from(extent))
        );
        let down = Point {
            x: original.rect.x + f64::from(extent / 2),
            y: original.rect.y + f64::from(extent / 2),
        };
        assert_eq!(f.driver.cursor_for(f.item, down), CursorKind::Move);
        translated_pointer(&f, item_input::LEFT_DOWN, down, false);
        f.settle();
        assert!(matches!(f.gesture(), Gesture::Moving(_)));
        let moved = Point {
            x: down.x + 3.0,
            y: down.y + 4.0,
        };
        translated_pointer(&f, item_input::MOUSE_MOVE, moved, false);
        assert_eq!(f.shown().window.rect.x, original.rect.x + 3.0);
        assert_eq!(f.shown().window.rect.y, original.rect.y + 4.0);
        assert_eq!(f.shown().window.scale, original.scale);
        translated_pointer(&f, item_input::LEFT_UP, moved, false);
        f.settle();
        assert_eq!(f.gesture(), Gesture::Idle);
        assert_eq!(
            f.saved().placement,
            f.shown().monitor.placement(f.shown().window)
        );
    }
}

#[test]
fn narrow_c_editor_handle_integer_pixels_keep_the_exact_drag_direction() {
    let edges = [
        (true, false, true, false),
        (false, false, true, false),
        (false, true, true, false),
        (false, true, false, false),
        (false, true, false, true),
        (false, false, false, true),
        (true, false, false, true),
        (true, false, false, false),
    ];
    for dpi in [96, 144] {
        let f = standard_fixture(
            dpi,
            f64::from(dpi) / 96.0,
            NormRect {
                right: 0.375,
                ..Default::default()
            },
        );
        f.command(Command::StartCrop(f.item));
        f.settle();
        let Gesture::Cropping { edit, .. } = f.gesture() else {
            panic!("crop editor")
        };
        let frame = geometry::crop_frame(&edit.session, edit.crop).unwrap();
        assert_eq!(
            (frame.width, frame.height),
            (30.0 * f64::from(dpi) / 96.0, 40.0 * f64::from(dpi) / 96.0)
        );
        let metrics = last_frame(&f).grips;
        for (index, handle) in render_plan::crop_handles(frame, metrics)
            .into_iter()
            .enumerate()
        {
            let (left, right, top, bottom) = edges[index];
            let expected = geometry::Hit::Edge {
                left,
                right,
                top,
                bottom,
            };
            let mut sample = None;
            for y in (handle.y.ceil() as i32)..((handle.y + handle.height).ceil() as i32) {
                for x in (handle.x.ceil() as i32)..((handle.x + handle.width).ceil() as i32) {
                    let point = Point {
                        x: x.into(),
                        y: y.into(),
                    };
                    assert_eq!(geometry::hit_test(frame, point, metrics), expected);
                    assert_eq!(
                        f.driver.cursor_for(f.item, point),
                        match index {
                            0 | 4 => CursorKind::DiagonalDown,
                            2 | 6 => CursorKind::DiagonalUp,
                            1 | 5 => CursorKind::Vertical,
                            _ => CursorKind::Horizontal,
                        }
                    );
                    sample = Some(point);
                }
            }
            // Adopt a real translated down/up for each handle as well as
            // checking every painted integer position against read-only input.
            let point = sample.expect("visible integer handle pixels");
            translated_pointer(&f, item_input::LEFT_DOWN, point, false);
            f.settle();
            let Gesture::Cropping {
                drag: Some(drag), ..
            } = f.gesture()
            else {
                panic!("crop drag")
            };
            assert_eq!(drag.hit, expected);
            translated_pointer(&f, item_input::LEFT_UP, point, false);
            f.settle();
            assert!(matches!(f.gesture(), Gesture::Cropping { drag: None, .. }));
        }
        f.key(ItemKey::Escape, false);
        f.settle();
    }
}
fn measured(dpi: u32) -> GripMetrics {
    // Deliberately not the assumed Windows widths, and x != y.
    GripMetrics::from_system(
        dpi,
        7 * dpi as i32 / 96,
        5 * dpi as i32 / 96,
        4 * dpi as i32 / 96,
    )
    .unwrap()
}
impl ScreenSource for GripScreens {
    fn monitors(&mut self) -> Result<Vec<Monitor>, String> {
        Ok(vec![Monitor {
            dpi: self.dpi.get(),
            ..primary()
        }])
    }
    fn cursor_monitor(&mut self) -> Result<Monitor, String> {
        Ok(self.monitors()?.remove(0))
    }
    fn grip_metrics(&mut self, dpi: u32) -> GripMetrics {
        measured(dpi)
    }
}
fn fixture(dpi: u32) -> (Fixture, Rc<Cell<u32>>) {
    let current_dpi = Rc::new(Cell::new(dpi));
    let f = Fixture::with_placement_and_screens(
        Placement {
            x: 100,
            y: 100,
            scale: 2.0,
            monitor_device: primary().device,
            monitor_work_rect: primary().work_rect,
            dpi,
        },
        Box::new(GripScreens {
            dpi: current_dpi.clone(),
        }),
    );
    (f, current_dpi)
}
fn last_frame(f: &Fixture) -> Frame {
    f.trace
        .draw_events
        .borrow()
        .iter()
        .rev()
        .find_map(|event| {
            if let DrawEvent::Draw(frame) = event {
                Some(frame.clone())
            } else {
                None
            }
        })
        .unwrap()
}

#[test]
fn resolved_os_grips_drive_cursors_hints_ctrl_crop_and_c_editor_handles() {
    for dpi in [96, 144] {
        let (f, _) = fixture(dpi);
        let metrics = measured(dpi);
        let rect = f.shown().window.rect;
        assert_eq!(f.driver.grip_metrics(dpi), metrics);
        assert_eq!(last_frame(&f).grips, metrics);
        let corner = Point {
            x: rect.x + metrics.corner,
            y: rect.y + 1.0,
        };
        assert_eq!(
            f.driver.cursor_for(f.item, corner),
            CursorKind::DiagonalDown
        );
        assert_eq!(
            f.driver.cursor_for(
                f.item,
                Point {
                    x: corner.x + 0.01,
                    ..corner
                }
            ),
            CursorKind::Vertical
        );
        translated_pointer(&f, item_input::LEFT_DOWN, corner, false);
        f.settle();
        assert!(matches!(
            f.gesture(),
            Gesture::Resizing(
                Drag {
                    hit: geometry::Hit::Edge {
                        left: true,
                        top: true,
                        ..
                    },
                    ..
                },
                ResizeKind::Normal
            )
        ));
        translated_pointer(&f, item_input::LEFT_UP, corner, false);
        f.settle();
        let edge = Point {
            x: rect.x + metrics.x,
            y: rect.y + rect.height / 2.0,
        };
        assert_eq!(f.driver.cursor_for(f.item, edge), CursorKind::Horizontal);
        assert_eq!(
            f.driver.cursor_for(
                f.item,
                Point {
                    x: edge.x + 0.01,
                    ..edge
                }
            ),
            CursorKind::Move
        );
        translated_pointer(&f, item_input::MOUSE_MOVE, edge, false);
        assert!(
            f.driver
                .engine
                .borrow()
                .state
                .as_ref()
                .unwrap()
                .pointer_presentation()
                .1
                .is_some()
        );
        translated_pointer(&f, item_input::LEFT_DOWN, edge, true);
        f.settle();
        assert!(matches!(
            f.gesture(),
            Gesture::Resizing(_, ResizeKind::Crop { .. })
        ));
        f.key(ItemKey::Escape, false);
        f.settle();

        // C editing uses the same physical test before mapping into source axes.
        for rotation in [Rotation90::Deg0, Rotation90::Deg90] {
            f.command(Command::SetView {
                item: f.item,
                view: ItemView {
                    rotation,
                    ..Default::default()
                },
            });
            f.settle();
            f.command(Command::StartCrop(f.item));
            f.settle();
            let Gesture::Cropping { edit, .. } = f.gesture() else {
                panic!("crop editor")
            };
            let frame = geometry::crop_frame(&edit.session, edit.crop).unwrap();
            let point = Point {
                x: frame.x + metrics.x,
                y: frame.y + frame.height / 2.0,
            };
            assert_eq!(f.driver.cursor_for(f.item, point), CursorKind::Horizontal);
            assert_eq!(last_frame(&f).grips, metrics);
            let handles = render_plan::crop_handles(frame, last_frame(&f).grips);
            assert_eq!(handles[0].width, metrics.x.min(frame.width / 2.0));
            assert_eq!(handles[0].height, metrics.y.min(frame.height / 2.0));
            translated_pointer(&f, item_input::LEFT_DOWN, point, false);
            f.settle();
            let Gesture::Cropping {
                drag: Some(drag), ..
            } = f.gesture()
            else {
                panic!("crop drag")
            };
            assert_eq!(
                drag.hit,
                geometry::source_hit(
                    &edit.session.original_view,
                    geometry::Hit::Edge {
                        left: true,
                        right: false,
                        top: false,
                        bottom: false
                    }
                )
            );
            f.key(ItemKey::Escape, false);
            f.settle();
        }
    }
}

#[test]
fn dpi_result_adopts_new_os_grips_before_the_resized_frame_is_drawn() {
    for synchronous in [false, true] {
        let (f, current_dpi) = fixture(96);
        let mut monitor = primary();
        monitor.dpi = 144;
        let mut suggested = f.shown().window.rect;
        suggested.width *= 1.5;
        suggested.height *= 1.5;
        // Synchronous native result seam; force the normal host SetWindow path.
        let item = f.item;
        let notify = move |driver: &Rc<Driver>| {
            current_dpi.set(144);
            driver.window_event(Event::DpiChanged {
                item,
                suggested,
                monitor,
            });
        };
        if synchronous {
            f.inject(Trigger::Window, notify);
            f.command(Command::StartCrop(f.item));
        } else {
            notify(&f.driver);
        }
        f.settle();
        assert_eq!(f.shown().monitor.dpi, 144);
        assert_eq!(f.driver.grip_metrics(144), measured(144));
        assert_eq!(last_frame(&f).dpi, 144);
        assert_eq!(last_frame(&f).grips, measured(144));
        let rect = f.shown().window.rect;
        let point = Point {
            x: rect.x + measured(144).x,
            y: rect.y + rect.height / 2.0,
        };
        assert_eq!(f.driver.cursor_for(f.item, point), CursorKind::Horizontal);
    }
}

#[test]
fn headless_source_without_os_metrics_uses_the_same_expected_frame_for_input_and_drawing() {
    let f = Fixture::new();
    let rect = f.shown().window.rect;
    let point = Point {
        x: rect.x + 8.0,
        y: rect.y + rect.height / 2.0,
    };
    assert_eq!(f.driver.cursor_for(f.item, point), CursorKind::Horizontal);
    assert_eq!(last_frame(&f).grips, GripMetrics::assumed(96));
    translated_pointer(&f, item_input::LEFT_DOWN, point, false);
    f.settle();
    assert!(matches!(
        f.gesture(),
        Gesture::Resizing(_, ResizeKind::Normal)
    ));
}
