use super::*;

const OLD: &str = r##"{"v":1,"m":[{"k":"e","l":0,"t":0,"r":1,"b":1},{"k":"r","l":0,"t":0,"r":1,"b":1},{"k":"t","x":0.5,"y":0.5,"s":16,"text":"地点"}]}"##;

#[test]
fn legacy_json_and_arbitrary_styles_roundtrip_keep_v1_keys() {
    let mut marks = from_json(OLD).unwrap();
    for mark in &marks {
        match mark {
            Mark::Ellipse { color, width, .. } | Mark::Box { color, width, .. } => {
                assert_eq!((*color, *width), (MarkColor(0xE5262E), 3.0));
            }
            Mark::Text { color, .. } => assert_eq!(*color, MarkColor(0xE5262E)),
        }
    }
    let default_json: serde_json::Value = serde_json::from_str(&to_json(&marks).unwrap()).unwrap();
    for mark in default_json["m"].as_array().unwrap() {
        assert_eq!(mark["c"], "#E5262E");
        if mark["k"] != "t" {
            assert_eq!(mark["w"].as_f64(), Some(3.0));
        }
    }
    for mark in &mut marks {
        match mark {
            Mark::Ellipse { color, width, .. } | Mark::Box { color, width, .. } => {
                *color = MarkColor(0x123456);
                *width = 7.5;
            }
            Mark::Text { color, .. } => *color = MarkColor(0xabcdef),
        }
    }
    let json = to_json(&marks).unwrap();
    assert_eq!(from_json(&json).unwrap(), marks);
    let old: serde_json::Value = serde_json::from_str(OLD).unwrap();
    let new: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(new["v"], 1);
    for (old, new) in old["m"]
        .as_array()
        .unwrap()
        .iter()
        .zip(new["m"].as_array().unwrap())
    {
        for (key, value) in old.as_object().unwrap() {
            if value.is_number() {
                assert_eq!(new[key].as_f64(), value.as_f64());
            } else {
                assert_eq!(&new[key], value);
            }
        }
        assert!(new.get("c").is_some());
        if new["k"] != "t" {
            assert!(new.get("w").is_some());
        }
    }
    assert_eq!(MarkStyle::default().color, MarkColor(0xE5262E));
    assert_eq!(MarkStyle::default().width, 3.0);
}

#[test]
fn colors_above_rgb_range_reject_all_mark_variants() {
    let color = MarkColor(0x1000000);
    for mark in [
        Mark::Ellipse {
            rect: NormRect::default(),
            color,
            width: 3.0,
        },
        Mark::Box {
            rect: NormRect::default(),
            color,
            width: 3.0,
        },
        Mark::Text {
            at: Point { x: 0.5, y: 0.5 },
            size: 16.0,
            text: "text".into(),
            color,
        },
    ] {
        assert!(!valid(&mark));
        assert!(to_json(&[mark]).is_err());
    }
}

#[test]
fn width_five_halo_is_visible_and_erasable_three_pixels_outside_clip() {
    let rect = Rect {
        x: -83.0,
        y: 20.0,
        width: 80.0,
        height: 80.0,
    };
    let clip = Rect {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 120.0,
    };
    for ellipse in [false, true] {
        for width in [2.0, 3.0, 5.0] {
            let visible = width == 5.0;
            assert_eq!(
                painted_visible(rect, ellipse, clip, 0.75 * f64::from(width)),
                visible
            );
            let shape = if ellipse {
                DrawnShape::Ellipse(rect, width)
            } else {
                DrawnShape::Box(rect, width)
            };
            let drawn = DrawnMarks {
                revision: 1,
                dpi: 96,
                clip,
                shapes: vec![DrawnMark { index: 0, shape }],
            };
            assert_eq!(
                drawn.hit_revision(1, Point { x: 0.1, y: 60.0 }),
                visible.then_some(0)
            );
        }
    }
}

#[test]
fn present_null_malformed_and_out_of_range_styles_are_rejected() {
    let base: serde_json::Value = serde_json::from_str(OLD).unwrap();
    for bad in [
        serde_json::json!("red"),
        serde_json::json!("#E5262"),
        serde_json::json!("E5262E"),
        serde_json::json!(12),
        serde_json::Value::Null,
        serde_json::json!({}),
        serde_json::json!("#１２３４５６"),
    ] {
        for i in 0..3 {
            let mut v = base.clone();
            v["m"][i]["c"] = bad.clone();
            assert!(from_json(&v.to_string()).is_err());
        }
    }
    for bad in [
        serde_json::json!(0),
        serde_json::json!(13),
        serde_json::json!(0.99999999),
        serde_json::json!(12.00000001),
        serde_json::json!("3"),
        serde_json::Value::Null,
        serde_json::json!([]),
    ] {
        for i in 0..2 {
            let mut v = base.clone();
            v["m"][i]["w"] = bad.clone();
            assert!(from_json(&v.to_string()).is_err());
        }
        let mut v = base.clone();
        v["m"][2]["w"] = bad;
        assert!(from_json(&v.to_string()).is_ok());
    }
    for width in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, 13.0] {
        assert!(
            to_json(&[Mark::Box {
                rect: NormRect::default(),
                color: LEGACY_COLOR,
                width
            }])
            .is_err()
        );
    }
}

#[test]
fn halo_uses_luminance_for_presets_and_arbitrary_rgb() {
    for (i, (color, _)) in COLORS.iter().enumerate() {
        assert_eq!(
            halo_for(*color),
            MarkColor(if i == 3 || i == 4 { 0x1A1A1A } else { 0xFFFFFF })
        );
    }
    assert_eq!(halo_for(MarkColor(0xEEEEEE)), MarkColor(0x1A1A1A));
    assert_eq!(halo_for(MarkColor(0x123456)), MarkColor(0xFFFFFF));
}

fn center(r: Rect) -> Point {
    Point {
        x: r.x + r.width / 2.0,
        y: r.y + r.height / 2.0,
    }
}

#[test]
fn toolbar_layout_keeps_tools_fixed_and_hits_whole_open_frame() {
    for dpi in [96, 120, 144] {
        let u = f64::from(dpi) / 96.0;
        let rect = Rect {
            x: -300.0,
            y: 50.0,
            width: 300.0 * u,
            height: 180.0 * u,
        };
        let grips = GripMetrics::assumed(dpi);
        let idle = toolbar_layout(rect, dpi, grips, ToolbarView::default()).unwrap();
        for tool in TOOLS {
            for open in [false, true] {
                let view = ToolbarView {
                    selected: Some(tool),
                    style_open: open,
                    ..ToolbarView::default()
                };
                let band = toolbar_layout(rect, dpi, grips, view).unwrap();
                assert_eq!(band.buttons, idle.buttons);
                for (i, r) in band.buttons.iter().enumerate() {
                    assert_eq!(band.hit(center(*r)), Some(ToolbarHit::Tool(TOOLS[i])));
                }
                assert_eq!(band.style_button.is_some(), tool != Tool::Eraser);
                if let Some(r) = band.style_button {
                    assert_eq!(band.hit(center(r)), Some(ToolbarHit::StyleButton));
                }
                assert_eq!(
                    band.colors.len(),
                    if open && tool != Tool::Eraser { 6 } else { 0 }
                );
                for (i, r) in band.colors.iter().enumerate() {
                    assert_eq!(band.hit(center(*r)), Some(ToolbarHit::Color(i)));
                }
                for (i, r) in band.sizes.iter().enumerate() {
                    assert_eq!(band.hit(center(*r)), Some(ToolbarHit::Size(i)));
                }
                assert_eq!(
                    band.hit(Point {
                        x: band.bounds.x + u,
                        y: band.bounds.y + u
                    }),
                    Some(ToolbarHit::Background)
                );
                assert_eq!(
                    band.hit(Point {
                        x: band.bounds.x - u,
                        y: band.bounds.y
                    }),
                    None
                );
            }
        }
        let view = ToolbarView {
            selected: Some(Tool::Text),
            style_open: true,
            ..ToolbarView::default()
        };
        for width in [240.0, 257.0, 258.0, 259.0, 300.0] {
            for height in [80.0, 89.0, 90.0, 91.0, 180.0] {
                let r = Rect {
                    width: width * u,
                    height: height * u,
                    ..rect
                };
                let band = toolbar_layout(r, dpi, grips, view).unwrap();
                assert_eq!(band.style_button.is_some(), !band.colors.is_empty());
                assert_eq!(
                    band.style_button.is_some(),
                    width >= 258.0 && height >= 90.0
                );
                if band.style_button.is_some() {
                    assert!(band.bounds.x >= r.x + grips.corner.max(grips.x));
                    assert!(band.bounds.y + band.bounds.height + 24.0 * u <= r.y + r.height);
                }
            }
        }
    }
}

#[test]
fn eraser_visibility_and_tolerance_use_each_outline_width() {
    for ellipse in [false, true] {
        for width in [2.0, 5.0, 12.0] {
            let r = Rect {
                x: -70.0,
                y: 20.0,
                width: 66.0,
                height: 80.0,
            };
            let shape = if ellipse {
                DrawnShape::Ellipse(r, width)
            } else {
                DrawnShape::Box(r, width)
            };
            let drawn = DrawnMarks {
                revision: 1,
                dpi: 96,
                clip: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 100.0,
                    height: 120.0,
                },
                shapes: vec![DrawnMark { index: 0, shape }],
            };
            assert_eq!(
                drawn.hit_revision(1, Point { x: 0.1, y: 60.0 }),
                if width == 12.0 { Some(0) } else { None }
            );
            let r = Rect {
                x: 20.0,
                y: 20.0,
                width: 80.0,
                height: 80.0,
            };
            let mut drawn = drawn;
            drawn.clip.width = 140.0;
            drawn.shapes[0].shape = if ellipse {
                DrawnShape::Ellipse(r, width)
            } else {
                DrawnShape::Box(r, width)
            };
            assert_eq!(
                drawn.hit_revision(1, Point { x: 107.0, y: 60.0 }),
                if width == 12.0 { Some(0) } else { None }
            );
        }
    }
}
