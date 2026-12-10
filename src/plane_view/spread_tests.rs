//! Spread placement, support topology and affine input regressions; no GPU/window required.
use super::spread::*;
use super::*;
use crate::displayed_image_transform::{RectPixelFit, ResolvedDisplayPlacement};
use crate::rotation_db::Rotation;
use crate::settings::FullscreenFitMode;
use egui::{pos2, vec2};

fn full() -> Rect {
    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.))
}
fn fixture(sizes: [Vec2; 2], mode: FullscreenFitMode, gap: f32) -> PlaneSpreadCoverInput {
    let canvas = Rect::from_min_size(Pos2::ZERO, vec2(1000., 700.));
    let singles = sizes.map(|size| revision_tests::fixture(canvas, size));
    let pages = std::array::from_fn(|slot| {
        Some(SpreadPageInput {
            transform: singles[slot].transform,
            layout_size: sizes[slot],
        })
    });
    PlaneSpreadCoverInput::new(
        SpreadGeometryInput {
            layout_sizes: sizes,
            content: [None, None],
            pages,
            viewport: canvas,
            pixels_per_point: 1.,
            fit_mode: mode,
            specified: Default::default(),
            specified_max: 10000,
            limits: Default::default(),
            gap,
        },
        singles.map(|single| single.material),
    )
    .unwrap()
}
fn normal(zoom: f32, pan: Vec2) -> ResolvedDisplayPlacement {
    ResolvedDisplayPlacement::Normal {
        zoom_pan: Some((zoom, pan)),
    }
}
fn close(a: f32, b: f32) {
    assert!((a - b).abs() < 0.003, "{a} != {b}");
}
fn close_rect(a: Rect, b: Rect) {
    close(a.left(), b.left());
    close(a.right(), b.right());
    close(a.top(), b.top());
    close(a.bottom(), b.bottom());
}
fn rebuild(input: PlaneSpreadCoverInput) -> PlaneSpreadCoverInput {
    PlaneSpreadCoverInput::new(input.geometry, input.materials).unwrap()
}

/// The released 2D operation order, independently written here to catch changes in extraction
/// (especially its Z gap division, two contains, per-page snaps and final joint alignment).
fn released_placement(
    input: SpreadGeometryInput,
    placement: ResolvedDisplayPlacement,
) -> SpreadPagePlacement {
    let (geometry, fit) = crate::ui_fullscreen::canonical_demand::spread_auto_layout(
        input.layout_sizes,
        input.content,
        input.fit_mode,
        input.specified,
        input.specified_max,
        input.viewport,
        input.gap,
        input.limits,
    )
    .unwrap();
    let (zoom_pan, z_active) = match placement {
        ResolvedDisplayPlacement::Normal { zoom_pan } => (zoom_pan, false),
        ResolvedDisplayPlacement::Z {
            zoom_pan, active, ..
        } => (zoom_pan, active),
        _ => panic!(),
    };
    let (scale, base_center) = zoom_pan
        .map_or((fit.scale, input.viewport.center()), |(zoom, pan)| {
            (fit.scale * zoom, input.viewport.center() + pan)
        });
    let effective_gap = if z_active {
        fit.gap * (scale / fit.scale.max(f32::EPSILON))
    } else {
        fit.gap
    };
    let rects = crate::ui_fullscreen::layout_spread_page_rects_with_pixel_fit(
        base_center - geometry.content_center_offset * scale,
        geometry,
        scale,
        effective_gap,
        input.pixels_per_point,
        input.content[0].unwrap_or(full()),
        input.content[1].unwrap_or(full()),
        input.content.iter().any(Option::is_some),
        RectPixelFit::Texels,
    );
    let frames = [rects.left_rect, rects.right_rect];
    let mut pages = std::array::from_fn(|slot| {
        input.pages[slot].and_then(|page| {
            crate::ui_fullscreen::canonical_demand::spread_page_transform(
                crate::displayed_image_transform::DisplayedImageTransformInput {
                    mirror_x: false,
                    pixel_fit: RectPixelFit::Texels,
                    placement,
                    viewport_rect: input.viewport,
                    pixels_per_point: input.pixels_per_point,
                    content_bbox: input.content[slot],
                    ..page.transform
                },
                page.layout_size,
                frames[slot],
            )
        })
    });
    let (offsets, unit, spine) = if let [Some(left), Some(right)] = pages {
        let offsets = crate::ui_fullscreen::align_spread_pages_for_gap_with_pixel_fit(
            &left,
            &right,
            (effective_gap.max(0.) * input.pixels_per_point).round(),
            input.pixels_per_point,
            RectPixelFit::Texels,
        );
        let left = left.translated_by(offsets.0);
        let right = right.translated_by(offsets.1);
        pages = [Some(left), Some(right)];
        (
            offsets,
            Some(left.paint_rect.union(right.paint_rect)),
            (left.paint_rect.right(), right.paint_rect.left()),
        )
    } else {
        (
            (Vec2::ZERO, Vec2::ZERO),
            None,
            (
                rects.spine.0 - rects.spine.1 * 0.5,
                rects.spine.0 + rects.spine.1 * 0.5,
            ),
        )
    };
    SpreadPagePlacement {
        rects,
        offsets,
        unit,
        pages,
        spine,
        fit_scale: fit.scale,
        gap: effective_gap,
    }
}

#[test]
fn spread_plane_texels_matches_released_resolver_matrix() {
    for reverse in [false, true] {
        for mode in [FullscreenFitMode::Page, FullscreenFitMode::Original] {
            for rotation in [Rotation::None, Rotation::Cw90] {
                for gap in [0., 200.] {
                    for fallback in [false, true] {
                        let mut input =
                            fixture([vec2(613., 791.), vec2(437., 903.)], mode, gap).geometry;
                        if reverse {
                            input.layout_sizes.swap(0, 1);
                            input.pages.swap(0, 1);
                        }
                        if rotation == Rotation::Cw90 {
                            input.layout_sizes = input.layout_sizes.map(|s| vec2(s.y, s.x));
                        }
                        for page in input.pages.iter_mut().flatten() {
                            page.transform.rotation = rotation;
                        }
                        input.content = [
                            Some(Rect::from_min_max(pos2(0.13, 0.07), pos2(0.83, 0.91))),
                            None,
                        ];
                        if fallback {
                            input.pages[0].as_mut().unwrap().transform.texture_size =
                                vec2(83., 107.);
                            // Layout already selected its original candidate. The actual fallback
                            // keeps its own independent accepted layout basis.
                            input.pages[0].as_mut().unwrap().layout_size = vec2(83., 107.);
                        }
                        // These owned values are also the captured-repaint contract: no live App
                        // settings, resources or resolver mutations can enter either call.
                        let captured = input;
                        for placement in [
                            normal(0.4, vec2(0.31, -0.73)),
                            normal(1.37, vec2(-17., 31.)),
                            ResolvedDisplayPlacement::Z {
                                active: true,
                                factor: 2.,
                                zoom_pan: Some((1.7, vec2(8., -4.))),
                                singleton_side: Default::default(),
                                singleton_gap: 0.,
                            },
                        ] {
                            let expected = released_placement(captured, placement);
                            let actual = resolve_spread_page_transforms(
                                captured,
                                placement,
                                RectPixelFit::Texels,
                            )
                            .unwrap();
                            assert_eq!(actual.rects.left_rect, expected.rects.left_rect);
                            assert_eq!(actual.rects.right_rect, expected.rects.right_rect);
                            assert_eq!(actual.rects.left_hit_rect, expected.rects.left_hit_rect);
                            assert_eq!(actual.rects.right_hit_rect, expected.rects.right_hit_rect);
                            assert_eq!(actual.pages, expected.pages);
                            assert_eq!(actual.offsets, expected.offsets);
                            assert_eq!(actual.unit, expected.unit);
                            assert_eq!(actual.spine, expected.spine);
                            assert_eq!(actual.fit_scale, expected.fit_scale);
                            assert_eq!(actual.gap, expected.gap);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn spread_plane_actual_spine_uses_aligned_paint_and_keeps_gap_constant() {
    let input = fixture(
        [vec2(251., 250.), vec2(252., 250.)],
        FullscreenFitMode::Original,
        10.,
    );
    for fit in [RectPixelFit::Texels, RectPixelFit::Proportional] {
        for zoom in [0.4, 1., 4.5] {
            let placed = input.resolve(zoom, vec2(0., 0.), fit).unwrap();
            let left = placed.pages[0].unwrap().paint_rect;
            let right = placed.pages[1].unwrap().paint_rect;
            assert_eq!(placed.spine, (left.right(), right.left()));
            close(placed.spine.1 - placed.spine.0, 10.);
        }
    }
}

#[test]
fn spread_plane_proportional_placement_is_affine_in_pan_and_zoom() {
    for mode in [FullscreenFitMode::Page, FullscreenFitMode::Original] {
        for gap in [0., 200.] {
            let mut input = fixture([vec2(613., 791.), vec2(437., 903.)], mode, gap);
            input.geometry.content = [
                Some(Rect::from_min_max(pos2(0.1, 0.2), pos2(0.8, 0.93))),
                Some(Rect::from_min_max(pos2(0.3, 0.07), pos2(0.9, 0.8))),
            ];
            // A fallback raster may have a different aspect from its fixed layout candidate.
            input.geometry.pages[0]
                .as_mut()
                .unwrap()
                .transform
                .texture_size = vec2(123., 160.);
            for pan in [Vec2::ZERO, vec2(0.37, -49.73)] {
                let a = input.resolve(0.4, pan, RectPixelFit::Proportional).unwrap();
                let b = input.resolve(1.4, pan, RectPixelFit::Proportional).unwrap();
                let mid = input.resolve(0.9, pan, RectPixelFit::Proportional).unwrap();
                for slot in 0..2 {
                    let ra = a.pages[slot].unwrap().paint_rect;
                    let rb = b.pages[slot].unwrap().paint_rect;
                    let rm = mid.pages[slot].unwrap().paint_rect;
                    close_rect(
                        rm,
                        Rect::from_min_max(
                            ra.min + (rb.min - ra.min) * 0.5,
                            ra.max + (rb.max - ra.max) * 0.5,
                        ),
                    );
                    let zero = input
                        .resolve(0.9, Vec2::ZERO, RectPixelFit::Proportional)
                        .unwrap();
                    close_rect(rm, zero.pages[slot].unwrap().paint_rect.translate(pan));
                }
            }
        }
    }
}

#[test]
fn spread_plane_z_scales_gap_and_incomplete_material_preserves_other_page() {
    let mut input = fixture(
        [vec2(251., 250.), vec2(252., 250.)],
        FullscreenFitMode::Page,
        10.,
    );
    let z = ResolvedDisplayPlacement::Z {
        active: true,
        factor: 2.,
        zoom_pan: Some((2., Vec2::ZERO)),
        singleton_side: Default::default(),
        singleton_gap: 0.,
    };
    let placed = resolve_spread_page_transforms(input.geometry, z, RectPixelFit::Texels).unwrap();
    close(placed.spine.1 - placed.spine.0, 20.);
    input.geometry.pages[0] = None;
    let partial = resolve_spread_page_transforms(
        input.geometry,
        normal(1., Vec2::ZERO),
        RectPixelFit::Texels,
    )
    .unwrap();
    assert!(partial.pages[0].is_none());
    assert!(partial.pages[1].is_some());
    assert!(partial.unit.is_none());
    assert_eq!(partial.offsets, (Vec2::ZERO, Vec2::ZERO));
}

#[test]
fn spread_plane_tiny_inner_missing_strip_is_only_at_every_scale() {
    for missing in [1. / 100., 1. / 1_000_000.] {
        let mut input = fixture(
            [vec2(103., 99.), vec2(100., 100.)],
            FullscreenFitMode::Original,
            10.,
        );
        input.materials[0].coverage.max.x = 1. - missing;
        let input = rebuild(input);
        assert!(matches!(
            input.composition,
            PlaneSpreadQComposition::Only(_)
        ));
        for fit in [RectPixelFit::Texels, RectPixelFit::Proportional] {
            for zoom in [0.4, 1., 5.] {
                let q = input.quad(zoom, Vec2::ZERO, fit).unwrap();
                let placement = input.resolve(zoom, Vec2::ZERO, fit).unwrap();
                let PlaneSpreadQComposition::Only(slot) = input.composition else {
                    panic!()
                };
                close_rect(
                    Rect::from_points(&q),
                    Rect::from_points(
                        &plane_effective_quad(
                            &placement.pages[slot].unwrap(),
                            input.materials[slot],
                        )
                        .unwrap(),
                    ),
                );
            }
        }
    }
}

#[test]
fn spread_plane_crop_endpoint_is_not_source_outer_edge_but_full_material_is_joined() {
    let mut input = fixture([vec2(100., 100.); 2], FullscreenFitMode::Original, 0.);
    input.geometry.content[0] = Some(Rect::from_min_max(pos2(0., 0.), pos2(0.8, 1.)));
    input.materials[0].coverage.max.x = 0.8;
    assert!(matches!(
        rebuild(input).composition,
        PlaneSpreadQComposition::Only(_)
    ));
    input.materials[0].coverage = full();
    let input = rebuild(input);
    assert_eq!(input.composition, PlaneSpreadQComposition::Joined);
    let placed = input
        .resolve(0.12, Vec2::ZERO, RectPixelFit::Texels)
        .unwrap();
    let support = Rect::from_points(
        &plane_effective_quad(&placed.pages[0].unwrap(), input.materials[0]).unwrap(),
    );
    close(support.right(), placed.spine.0);
}

#[test]
fn spread_plane_inner_source_edge_follows_quarter_turn() {
    for rotation in [
        Rotation::None,
        Rotation::Cw90,
        Rotation::Cw180,
        Rotation::Cw270,
    ] {
        let mut input = fixture([vec2(100., 100.); 2], FullscreenFitMode::Original, 0.);
        input.geometry.pages[0].as_mut().unwrap().transform.rotation = rotation;
        // The clipped interior source never reaches any source outer edge.
        input.materials[0].sampler_roi = Rect::from_min_max(pos2(0.1, 0.1), pos2(0.9, 0.9));
        assert!(matches!(
            rebuild(input).composition,
            PlaneSpreadQComposition::Only(_)
        ));
        input.materials[0].sampler_roi = full();
        assert_eq!(rebuild(input).composition, PlaneSpreadQComposition::Joined);
    }
}

#[test]
fn spread_plane_only_ties_choose_left_and_vertical_disjoint_uses_larger_support() {
    let mut input = fixture([vec2(100., 100.); 2], FullscreenFitMode::Original, 0.);
    input.materials[0].sampler_roi = Rect::from_min_max(pos2(0., 0.), pos2(0.5, 1.));
    input.materials[1].sampler_roi = Rect::from_min_max(pos2(0.5, 0.), pos2(1., 1.));
    assert_eq!(rebuild(input).composition, PlaneSpreadQComposition::Only(0));
    input.materials[0].sampler_roi = full();
    input.materials[1].sampler_roi = full();
    input.geometry.content = [
        Some(Rect::from_min_max(pos2(0., 0.), pos2(1., 0.3))),
        Some(Rect::from_min_max(pos2(0., 0.7), pos2(1., 1.))),
    ];
    assert!(matches!(
        rebuild(input).composition,
        PlaneSpreadQComposition::Only(_)
    ));
}

#[test]
fn spread_plane_only_equal_area_choice_is_independent_of_canvas_gap_and_dpi() {
    let mut input = fixture(
        [vec2(100., 200.), vec2(200., 100.)],
        FullscreenFitMode::Original,
        0.,
    );
    input.materials[0].coverage.max.x = 0.5;
    input.materials[1].coverage.min.x = 0.5;
    for ppp in [1., 1.25, 2.] {
        for gap in [0., 200.] {
            for viewport in [
                Rect::from_min_size(Pos2::ZERO, vec2(1000., 700.)),
                Rect::from_min_size(pos2(-7300.37, 1301.73), vec2(307., 913.)),
            ] {
                input.geometry.pixels_per_point = ppp;
                input.geometry.viewport = viewport;
                input.geometry.gap = gap;
                input.geometry.limits.pixels_per_point = ppp;
                assert_eq!(rebuild(input).composition, PlaneSpreadQComposition::Only(0));
            }
        }
    }
}

#[test]
fn spread_plane_joined_q_is_covered_by_supports_and_actual_gap() {
    let mut input = fixture(
        [vec2(251., 250.), vec2(187., 250.)],
        FullscreenFitMode::Page,
        200.,
    );
    input.geometry.content = [
        Some(Rect::from_min_max(pos2(0.1, 0.1), pos2(1., 0.8))),
        Some(Rect::from_min_max(pos2(0., 0.3), pos2(0.9, 1.))),
    ];
    let input = rebuild(input);
    assert_eq!(input.composition, PlaneSpreadQComposition::Joined);
    for fit in [RectPixelFit::Texels, RectPixelFit::Proportional] {
        let placed = input.resolve(1.3, vec2(0.31, -0.73), fit).unwrap();
        let supports = std::array::from_fn::<_, 2, _>(|slot| {
            Rect::from_points(
                &plane_effective_quad(&placed.pages[slot].unwrap(), input.materials[slot]).unwrap(),
            )
        });
        let q = Rect::from_points(&input.quad(1.3, vec2(0.31, -0.73), fit).unwrap());
        let gap = Rect::from_min_max(
            pos2(placed.spine.0, q.top()),
            pos2(placed.spine.1, q.bottom()),
        );
        for y in 0..=10 {
            for x in 0..=100 {
                let p = q.min + q.size() * vec2(x as f32 / 100., y as f32 / 10.);
                assert!(
                    supports[0].expand(0.001).contains(p)
                        || gap.expand(0.001).contains(p)
                        || supports[1].expand(0.001).contains(p)
                );
            }
        }
    }
}

#[test]
fn spread_plane_zoom_anchor_is_defined_on_pages_gap_margins_and_missing_material() {
    let mut input = fixture(
        [vec2(100., 97.), vec2(103., 100.)],
        FullscreenFitMode::Original,
        200.,
    );
    input.materials[0].coverage.max.x = 0.8;
    let input = rebuild(input);
    let current = input
        .resolve(0.7, vec2(17., -31.), RectPixelFit::Proportional)
        .unwrap();
    let spine_center = (current.spine.0 + current.spine.1) * 0.5;
    for x in [
        0.,
        current.spine.0 - 10.,
        current.spine.0,
        spine_center + 17.,
        current.spine.1,
        current.spine.1 + 10.,
        1000.,
    ] {
        for y in [0., 350., 700.] {
            let center = pos2(x, y);
            let a = input.zoom_about(0.7, vec2(17., -31.), 1.1, center).unwrap();
            let b = input.zoom_about(1.1, a, 2.7, center).unwrap();
            let direct = input.zoom_about(0.7, vec2(17., -31.), 2.7, center).unwrap();
            close(b.x, direct.x);
            close(b.y, direct.y);
            if x >= current.spine.0 && x <= current.spine.1 {
                let next = input
                    .resolve(2.7, direct, RectPixelFit::Proportional)
                    .unwrap();
                close((next.spine.0 + next.spine.1) * 0.5, spine_center);
            }
        }
    }
}

#[test]
fn spread_plane_affine_cover_solves_fixed_gap_once_and_preserves_single_margin() {
    let input = PlaneCoverInput::Spread(fixture(
        [vec2(100., 300.); 2],
        FullscreenFitMode::Page,
        200.,
    ));
    let (zoom, pan) = input.cover(1., Vec2::ZERO, pos2(850., 500.)).unwrap();
    let q = Rect::from_points(&input.quad(zoom, pan, RectPixelFit::Proportional).unwrap());
    let expanded = input.viewport().expand(PLANE_SPREAD_COVER_MARGIN_PHYSICAL);
    assert!(q.expand(0.002).contains_rect(expanded));
    let (next_zoom, next_pan) = input.cover(zoom, pan, pos2(850., 500.)).unwrap();
    close(zoom, next_zoom);
    close(pan.x, next_pan.x);
    close(pan.y, next_pan.y);
    assert_eq!(PLANE_COVER_MARGIN_PHYSICAL, 4.);
}

#[test]
fn spread_plane_rounding_error_stays_in_spread_margin_for_all_stages() {
    // Include near-integer page layout origins, fractional contain, collapse-to-one trim,
    // independent fallback aspect, physical ppp, final spine rounding and source maps.
    let mut empty_joint_supports = 0;
    for ppp in [1., 1.25, 1.5, 2.] {
        for mode in [FullscreenFitMode::Page, FullscreenFitMode::Original] {
            for trim in [
                None,
                Some(Rect::from_min_max(pos2(0.11, 0.07), pos2(0.89, 0.93))),
                Some(Rect::from_min_max(
                    pos2(0.4999, 0.4999),
                    pos2(0.5001, 0.5001),
                )),
            ] {
                for zoom in [0.4, 0.99999, 1., 1.00001, 3.73] {
                    let mut input = fixture([vec2(251., 250.), vec2(431., 373.)], mode, 10.);
                    input.geometry.pixels_per_point = ppp;
                    input.geometry.limits.pixels_per_point = ppp;
                    input.geometry.content = [trim, trim];
                    input.geometry.pages[0]
                        .as_mut()
                        .unwrap()
                        .transform
                        .texture_size = vec2(83., 82.);
                    let input = rebuild(input);
                    for pan in [vec2(0.49, 0.51), vec2(-1800.31, 1700.27)] {
                        let continuous = input.quad(zoom, pan, RectPixelFit::Proportional).unwrap();
                        assert_eq!(input.composition, PlaneSpreadQComposition::Joined);
                        let placement = input.resolve(zoom, pan, RectPixelFit::Texels).unwrap();
                        let pages = placement.pages.map(Option::unwrap);
                        let support = [0, 1].map(|slot| {
                            Rect::from_points(
                                &plane_effective_quad(&pages[slot], input.materials[slot]).unwrap(),
                            )
                        });
                        // One-pixel preservation of each independently quantized trim can put
                        // their vertical bands on adjacent rows. Keep comparing all four signed
                        // boundaries against delta even when the joint Q has no positive area.
                        let signed_texels = Rect::from_min_max(
                            pos2(support[0].left(), support[0].top().max(support[1].top())),
                            pos2(
                                support[1].right(),
                                support[0].bottom().min(support[1].bottom()),
                            ),
                        );
                        let texel_quad = input.quad(zoom, pan, RectPixelFit::Texels);
                        if signed_texels.is_positive() {
                            assert_eq!(
                                texel_quad.map(|q| Rect::from_points(&q)),
                                Some(signed_texels)
                            );
                        } else {
                            empty_joint_supports += 1;
                            assert!(trim.is_some_and(|r| r.height() < 0.001));
                            assert!(signed_texels.width() > 0.);
                            assert!(signed_texels.top() >= signed_texels.bottom());
                            for page_support in support {
                                assert!((page_support.height() * ppp - 1.).abs() < 0.001);
                            }
                            assert_eq!(texel_quad, None);
                            for lens in PlaneLensKind::ALL {
                                let params = [0, 1].map(|slot| {
                                    crate::plane_view_wgpu::PlaneRenderParams::screen_with_fill_mode(
                                        &pages[slot], input.geometry.viewport, Vec2::splat(0.5), 1.,
                                        lens, PlaneTilt::default(), input.materials[slot],
                                        &crate::ui_fullscreen::FsBgStyle::Solid(egui::Color32::WHITE),
                                        egui::Color32::BLACK, PlaneFillMode::Auto,
                                    ).0
                                });
                                let (params, fill) = params[0]
                                    .with_second_page(&params[1], placement.spine.0 * ppp)
                                    .with_effective_quad(texel_quad, PlaneFillMode::Auto);
                                assert_eq!(fill, 0.);
                                assert_eq!(params.values[2][0], 0.);
                                assert_eq!(params.values[24][0], 1.);
                            }
                        }
                        let signed_corners = [
                            signed_texels.left_top(),
                            signed_texels.right_top(),
                            signed_texels.right_bottom(),
                            signed_texels.left_bottom(),
                        ];
                        for (a, b) in continuous.into_iter().zip(signed_corners) {
                            assert!(
                                (a - b).abs().max_elem() * ppp
                                    <= PLANE_SPREAD_COVER_MARGIN_PHYSICAL,
                                "ppp={ppp} mode={mode:?} trim={trim:?} zoom={zoom} pan={pan:?} a={a:?} b={b:?}"
                            );
                        }
                    }
                }
            }
        }
    }
    assert!(
        empty_joint_supports > 0,
        "collapsed trim must exercise an empty joint Q"
    );
}

#[test]
fn spread_plane_total_error_at_coordinate_and_aspect_budget() {
    let limit = 16_384.;
    for ppp in [1., 1.25, 2.] {
        for size in [vec2(100., 3200.), vec2(3200., 100.), vec2(613., 791.)] {
            for rotation in [Rotation::None, Rotation::Cw90] {
                for partial in [false, true] {
                    let mut input = fixture([size, size * 0.77], FullscreenFitMode::Page, 200.);
                    input.geometry.pixels_per_point = ppp;
                    input.geometry.limits.pixels_per_point = ppp;
                    if rotation == Rotation::Cw90 {
                        input.geometry.layout_sizes =
                            input.geometry.layout_sizes.map(|s| vec2(s.y, s.x));
                    }
                    for slot in 0..2 {
                        let page = input.geometry.pages[slot].as_mut().unwrap();
                        page.transform.rotation = rotation;
                        // Integer-rounded provisional raster, independently of the unit layout.
                        page.transform.texture_size =
                            vec2((size.x / 7.).round(), (size.y / 7.).round());
                    }
                    input.geometry.content = [
                        Some(Rect::from_min_max(pos2(0.13, 0.08), pos2(0.91, 0.93))),
                        Some(Rect::from_min_max(pos2(0.17, 0.03), pos2(0.87, 0.96))),
                    ];
                    if partial {
                        input.materials[0].coverage.max.x = 0.83;
                    }
                    let input = rebuild(input);
                    for zoom in [0.4, 1., 1.73, 3.] {
                        let zero = input
                            .resolve(zoom, Vec2::ZERO, RectPixelFit::Proportional)
                            .unwrap();
                        let bounds = zero
                            .pages
                            .into_iter()
                            .flatten()
                            .fold(Rect::NOTHING, |r, p| r.union(p.full_image_rect));
                        for negative in [false, true] {
                            let pan = if negative {
                                vec2(
                                    (-limit + 32.) / ppp - bounds.left(),
                                    (-limit + 32.) / ppp - bounds.top(),
                                )
                            } else {
                                vec2(
                                    (limit - 32.) / ppp - bounds.right(),
                                    (limit - 32.) / ppp - bounds.bottom(),
                                )
                            };
                            let continuous =
                                input.quad(zoom, pan, RectPixelFit::Proportional).unwrap();
                            let actual = input.quad(zoom, pan, RectPixelFit::Texels).unwrap();
                            for (a, b) in continuous.into_iter().zip(actual) {
                                assert!(a.to_vec2().abs().max_elem() * ppp <= limit);
                                assert!(
                                    (a - b).abs().max_elem() * ppp
                                        <= PLANE_SPREAD_COVER_MARGIN_PHYSICAL,
                                    "ppp={ppp} size={size:?} rot={rotation:?} partial={partial} zoom={zoom} pan={pan:?} a={a:?} b={b:?}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn spread_plane_wheel_partition_uses_same_cover_and_no_layout_reclamp() {
    for gap in [0., 200.] {
        let spread = fixture(
            [vec2(251., 500.), vec2(252., 500.)],
            FullscreenFitMode::Page,
            gap,
        );
        let cover = PlaneCoverInput::Spread(spread);
        let anchor = PlaneViewAnchor {
            fs_idx: 0,
            items_generation: 1,
            unit: PlaneUnitIdentity::Spread([
                PlaneSpreadSlotIdentity {
                    idx: 0,
                    item: crate::item_identity::ItemId::NONE,
                    role: crate::ui_fullscreen::SpreadPageRole::Navigation,
                },
                PlaneSpreadSlotIdentity {
                    idx: 1,
                    item: crate::item_identity::ItemId::NONE,
                    role: crate::ui_fullscreen::SpreadPageRole::FrontCoverSupplement,
                },
            ]),
        };
        for center in [
            pos2(0., 0.),
            pos2(300., 350.),
            pos2(500., 350.),
            pos2(700., 350.),
            pos2(1000., 700.),
        ] {
            let step = |current, zoom, pan, notches| {
                plane_view_wheel_transition(PlaneViewWheelInput {
                    current,
                    anchor,
                    zoom,
                    pan,
                    pointer: Some(center),
                    canvas: cover.viewport(),
                    notches,
                    allowed: Ok(()),
                    step: Default::default(),
                    cover: Some(cover),
                    tilt_is_identity: true,
                    tilt_drag_owned: false,
                })
            };
            let joined = step(None, 0.4, Vec2::ZERO, 4.);
            let mut split = step(None, 0.4, Vec2::ZERO, 0.25);
            for _ in 0..15 {
                split = step(split.pose, split.zoom, split.pan, 0.25);
            }
            close(joined.zoom, split.zoom);
            assert!(
                (joined.pan - split.pan).length() < 0.02,
                "{joined:?} {split:?}"
            );
            assert_eq!(joined.pose.unwrap().strength, split.pose.unwrap().strength);
            let out = step(joined.pose, joined.zoom, joined.pan, -1.);
            assert_eq!(out.zoom, joined.zoom);
            assert_eq!(out.pan, joined.pan);
        }
    }
}

#[test]
fn spread_plane_minimum_overlap_matches_source_uv_bounds_at_proposed_placement() {
    for mode in [FullscreenFitMode::Page, FullscreenFitMode::Original] {
        for gap in [0., 200.] {
            let mut input = fixture([vec2(613., 791.), vec2(251., 250.)], mode, gap);
            input.geometry.content = [
                Some(Rect::from_min_max(pos2(0.13, 0.07), pos2(0.83, 0.91))),
                None,
            ];
            let cover = PlaneCoverInput::Spread(rebuild(input));
            for zoom in [0.4, 1., 3.] {
                for pan in [Vec2::ZERO, vec2(3000., -4000.), vec2(-3000., 4000.)] {
                    let placement = input
                        .resolve(zoom, pan, RectPixelFit::Proportional)
                        .unwrap();
                    let corrections = placement.pages.map(|page| {
                        let page = page.unwrap();
                        let uv = page.uv_rect;
                        let source_bounds = Rect::from_points(
                            &[
                                uv.left_top(),
                                uv.right_top(),
                                uv.right_bottom(),
                                uv.left_bottom(),
                            ]
                            .map(|p| page.source_normalized_to_screen(p)),
                        );
                        close_rect(
                            source_bounds,
                            Rect::from_points(&page.paint_quad().positions),
                        );
                        crate::ui_fullscreen::pan_correction_for_minimum_overlap(
                            source_bounds,
                            cover.viewport(),
                        )
                    });
                    let expected = if corrections[1].length_sq() < corrections[0].length_sq() {
                        corrections[1]
                    } else {
                        corrections[0]
                    };
                    assert_eq!(cover.minimum_overlap_correction(zoom, pan), Some(expected));
                }
            }
        }
    }
}
