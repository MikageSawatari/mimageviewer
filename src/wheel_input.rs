//! Wheel reads and consumption at the existing UI input owner.
//!
//! This boundary preserves egui 0.33's unit conversion, modifier-axis mapping,
//! and pass-wide aggregation. Read it only where the consumer already runs,
//! after any front popup has had the opportunity to consume its input.

use eframe::egui;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct WheelInput {
    pub(crate) delta: egui::Vec2,
    pub(crate) modifiers: egui::Modifiers,
    pub(crate) phase: egui::TouchPhase,
    pub(crate) source: egui::MouseWheelSource,
}

/// Identity is only an annotation of an unconsumed projection. The raw list is
/// never a source of movement. Existing earlier owners consume either the whole
/// wheel stream or a distinct modifier route, so equal remaining events retain
/// their order within that route.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct WheelSegment {
    pub(crate) input: WheelInput,
    pub(crate) vertical_before_axis_mapping: f32,
    pub(crate) first_raw_ordinal: Option<u32>,
    pub(crate) last_raw_ordinal: Option<u32>,
}

pub(crate) fn remaining_wheel_ordinals(input: &egui::InputState) -> Vec<Option<u32>> {
    let mut ordinals = vec![None; input.events.len()];
    let mut raw_end = input.raw.events.len();
    for (index, event) in input.events.iter().enumerate().rev() {
        if !matches!(event, egui::Event::MouseWheel { .. }) {
            continue;
        }
        if let Some(ordinal) = input.raw.events[..raw_end]
            .iter()
            .rposition(|raw| raw == event)
        {
            ordinals[index] = Some(ordinal as u32);
            raw_end = ordinal;
        }
    }
    ordinals
}

pub(crate) fn project_wheel_event(
    event: &egui::Event,
    options: egui::InputOptions,
    viewport_height: f32,
) -> Option<WheelInput> {
    let egui::Event::MouseWheel {
        unit,
        delta,
        modifiers,
        phase,
        source,
    } = event
    else {
        return None;
    };
    let mut delta = if *phase == egui::TouchPhase::Move {
        match unit {
            egui::MouseWheelUnit::Point => *delta,
            egui::MouseWheelUnit::Line => options.line_scroll_speed * *delta,
            egui::MouseWheelUnit::Page => viewport_height * *delta,
        }
    } else {
        egui::Vec2::ZERO
    };
    let horizontal = modifiers.matches_any(options.horizontal_scroll_modifier);
    let vertical = modifiers.matches_any(options.vertical_scroll_modifier);
    if horizontal && !vertical {
        delta = egui::vec2(delta.x + delta.y, 0.0);
    } else if vertical && !horizontal {
        delta = egui::vec2(0.0, delta.x + delta.y);
    }
    Some(WheelInput {
        delta,
        modifiers: *modifiers,
        phase: *phase,
        source: *source,
    })
}

/// Project only unconsumed events at the existing consumer boundary.
/// Adjacent events share one legacy aggregation unit only while their modifier,
/// source and phase agree. Gesture boundaries carry no movement.
pub(crate) fn remaining_wheel_inputs(
    input: &egui::InputState,
    options: egui::InputOptions,
) -> Vec<WheelInput> {
    remaining_wheel_segments(input, options)
        .into_iter()
        .map(|segment| segment.input)
        .collect()
}

pub(crate) fn remaining_wheel_segments(
    input: &egui::InputState,
    options: egui::InputOptions,
) -> Vec<WheelSegment> {
    let ordinals = remaining_wheel_ordinals(input);
    let mut segments: Vec<WheelSegment> = Vec::new();
    for (index, event) in input.events.iter().enumerate() {
        let Some(projected) = project_wheel_event(event, options, input.viewport_rect().height())
        else {
            continue;
        };
        let vertical_before_axis_mapping = match event {
            egui::Event::MouseWheel {
                unit,
                delta,
                phase: egui::TouchPhase::Move,
                ..
            } => match unit {
                egui::MouseWheelUnit::Point => delta.y,
                egui::MouseWheelUnit::Line => options.line_scroll_speed * delta.y,
                egui::MouseWheelUnit::Page => input.viewport_rect().height() * delta.y,
            },
            _ => 0.,
        };
        let WheelInput {
            delta,
            modifiers,
            phase,
            source,
        } = projected;
        if let Some(previous) = segments.last_mut()
            && previous.input.modifiers == modifiers
            && previous.input.phase == phase
            && previous.input.source == source
            && phase == egui::TouchPhase::Move
        {
            previous.input.delta += delta;
            previous.vertical_before_axis_mapping += vertical_before_axis_mapping;
            previous.last_raw_ordinal = ordinals[index];
        } else {
            segments.push(WheelSegment {
                vertical_before_axis_mapping,
                input: WheelInput {
                    delta,
                    modifiers,
                    phase,
                    source,
                },
                first_raw_ordinal: ordinals[index],
                last_raw_ordinal: ordinals[index],
            });
        }
    }
    segments
}

/// Claim exactly the projected interval. An equal modifier/source route later
/// in the pass may belong to a different page or to its music HUD.
pub(crate) fn consume_wheel_segment(ctx: &egui::Context, segment: WheelSegment) {
    let (Some(first), Some(last)) = (segment.first_raw_ordinal, segment.last_raw_ordinal) else {
        debug_assert!(
            false,
            "projected wheel interval must retain its delivered identity"
        );
        return;
    };
    ctx.input_mut(|input| {
        let ordinals = remaining_wheel_ordinals(input);
        let mut index = 0;
        let mut consumed = false;
        input.events.retain(|_| {
            let accepted = ordinals[index].is_some_and(|ordinal| (first..=last).contains(&ordinal));
            index += 1;
            consumed |= accepted;
            !accepted
        });
        if consumed {
            input.smooth_scroll_delta = egui::Vec2::ZERO;
            finish_raw_wheel_consumption(input);
        }
    });
}

/// Sum the current event projection for diagnostics and hover guards only.
/// Consumers that dispatch by modifiers must use the ordered segments above.
pub(crate) fn remaining_wheel_delta(
    input: &egui::InputState,
    options: egui::InputOptions,
) -> egui::Vec2 {
    remaining_wheel_inputs(input, options)
        .into_iter()
        .fold(egui::Vec2::ZERO, |sum, segment| sum + segment.delta)
}

/// Consume accepted event projections without removing a sibling wheel route.
/// The predicate is evaluated on each event, before same-condition aggregation.
pub(crate) fn consume_remaining_wheel_inputs(
    ctx: &egui::Context,
    mut accepts: impl FnMut(&WheelInput) -> bool,
) {
    let options = ctx.options(|o| o.input_options);
    ctx.input_mut(|input| {
        let height = input.viewport_rect().height();
        let mut consumed = false;
        input.events.retain(|event| {
            let Some(projected) = project_wheel_event(event, options, height) else {
                return true;
            };
            let accepted = accepts(&projected);
            consumed |= accepted;
            !accepted
        });
        if consumed {
            input.smooth_scroll_delta = egui::Vec2::ZERO;
            finish_raw_wheel_consumption(input);
        }
    });
}

/// Call only after removing at least one wheel event in this pass.
pub(crate) fn finish_raw_wheel_consumption(input: &mut egui::InputState) {
    // Raw owners do not use the smoothing tail. End it only when no sibling
    // wheel remains for another owner (including a popup ScrollArea).
    if !input
        .events
        .iter()
        .any(|event| matches!(event, egui::Event::MouseWheel { .. }))
    {
        input.discard_pending_scroll();
    }
}

/// Consume the whole stream after a raw-event owner has applied its movement.
pub(crate) fn consume_raw_wheel_input(ctx: &egui::Context) {
    ctx.input_mut(|input| {
        let before = input.events.len();
        input.smooth_scroll_delta = egui::Vec2::ZERO;
        input
            .events
            .retain(|event| !matches!(event, egui::Event::MouseWheel { .. }));
        if input.events.len() < before {
            finish_raw_wheel_consumption(input);
        }
    });
}

/// Suppress passthrough after the front UI has used this pass's wheel.
pub(crate) fn consume_popup_wheel_input(ctx: &egui::Context) {
    // Popup ScrollAreas scroll using the tail on later passes; preserve it,
    // while clearing this pass's delta even when there are no wheel events.
    ctx.input_mut(|input| {
        input.smooth_scroll_delta = egui::Vec2::ZERO;
        input
            .events
            .retain(|event| !matches!(event, egui::Event::MouseWheel { .. }));
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Real idle passes must have no PointerMoved events, and a refresh-sized
    /// dt must leave most of a Line notch queued on its input pass.
    pub(crate) fn smoothing_input(pass: u32, events: Vec<egui::Event>) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(600.0, 400.0),
            )),
            time: Some(1.0 + f64::from(pass) / 165.0),
            predicted_dt: 1.0 / 165.0,
            events,
            ..Default::default()
        }
    }

    pub(crate) fn repaint_delay(output: &egui::FullOutput) -> std::time::Duration {
        output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
    }

    fn wheel(
        unit: egui::MouseWheelUnit,
        delta: egui::Vec2,
        modifiers: egui::Modifiers,
    ) -> egui::Event {
        egui::Event::MouseWheel {
            unit,
            delta,
            modifiers,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        }
    }

    fn input(events: Vec<egui::Event>, modifiers: egui::Modifiers) -> egui::InputState {
        egui::InputState::default().begin_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(500.0, 300.0),
                )),
                events: std::iter::once(egui::Event::ModifiersChanged(modifiers))
                    .chain(events)
                    .collect(),
                ..Default::default()
            },
            false,
            1.0,
            egui::InputOptions {
                line_scroll_speed: 13.0,
                ..Default::default()
            },
        )
    }

    #[test]
    fn plane_segments_retain_only_unconsumed_pre_axis_vertical_in_each_unit() {
        let mods = egui::Modifiers::CTRL | egui::Modifiers::SHIFT;
        for (unit, scale) in [
            (egui::MouseWheelUnit::Point, 1.),
            (egui::MouseWheelUnit::Line, 13.),
            (egui::MouseWheelUnit::Page, 300.),
        ] {
            let state = input(
                vec![
                    wheel(unit, egui::vec2(7., 0.125), mods),
                    wheel(unit, egui::vec2(3., 0.375), mods),
                ],
                mods,
            );
            let segment = remaining_wheel_segments(&state, options())[0];
            assert_eq!(segment.vertical_before_axis_mapping, 0.5 * scale);
            assert_eq!(segment.input.delta.y, 0.);
            assert_eq!(segment.input.delta.x, 10.5 * scale);
        }
        let mut state = input(
            vec![wheel(
                egui::MouseWheelUnit::Point,
                egui::vec2(0., 40.),
                mods,
            )],
            mods,
        );
        state
            .events
            .retain(|event| !matches!(event, egui::Event::MouseWheel { .. }));
        assert!(
            remaining_wheel_segments(&state, options()).is_empty(),
            "an earlier popup's consumed raw event is not revived"
        );
    }

    #[test]
    fn egui037_wheel_extraction_preserves_legacy_unit_conversion() {
        for (unit, scale) in [
            (egui::MouseWheelUnit::Point, 1.0),
            (egui::MouseWheelUnit::Line, 13.0),
            (egui::MouseWheelUnit::Page, 300.0),
        ] {
            let delta = egui::vec2(2.0, -3.0);
            let state = input(
                vec![wheel(unit, delta, egui::Modifiers::NONE)],
                egui::Modifiers::NONE,
            );
            assert_eq!(
                remaining_wheel_inputs(&state, options())[0].delta,
                scale * delta
            );
        }
    }

    #[test]
    fn egui037_wheel_extraction_preserves_event_modifier_axis_mapping() {
        for (event_modifiers, expected) in [
            (egui::Modifiers::NONE, egui::vec2(2.0, 3.0)),
            (egui::Modifiers::SHIFT, egui::vec2(5.0, 0.0)),
            (egui::Modifiers::ALT, egui::vec2(0.0, 5.0)),
            (
                egui::Modifiers::SHIFT | egui::Modifiers::ALT,
                egui::vec2(2.0, 3.0),
            ),
        ] {
            let state = input(
                vec![wheel(
                    egui::MouseWheelUnit::Point,
                    egui::vec2(2.0, 3.0),
                    event_modifiers,
                )],
                egui::Modifiers::CTRL,
            );
            let remaining = remaining_wheel_inputs(&state, options())[0];
            assert_eq!(remaining.delta, expected);
            assert_eq!(remaining.modifiers, event_modifiers);
        }
    }

    fn options() -> egui::InputOptions {
        egui::InputOptions {
            line_scroll_speed: 13.0,
            ..Default::default()
        }
    }

    #[test]
    fn egui037_wheel_preserves_contiguous_aggregation_and_event_modifiers() {
        let state = input(
            vec![
                wheel(
                    egui::MouseWheelUnit::Point,
                    egui::vec2(0.0, 10.0),
                    egui::Modifiers::NONE,
                ),
                wheel(
                    egui::MouseWheelUnit::Point,
                    egui::vec2(0.0, 2.0),
                    egui::Modifiers::NONE,
                ),
                wheel(
                    egui::MouseWheelUnit::Point,
                    egui::vec2(0.0, -4.0),
                    egui::Modifiers::CTRL,
                ),
                wheel(
                    egui::MouseWheelUnit::Point,
                    egui::vec2(0.0, 1.0),
                    egui::Modifiers::NONE,
                ),
            ],
            egui::Modifiers::ALT,
        );
        let segments = remaining_wheel_inputs(&state, options());
        assert_eq!(segments.len(), 3);
        assert_eq!(
            segments.iter().map(|s| s.delta.y).collect::<Vec<_>>(),
            vec![12.0, -4.0, 1.0]
        );
        assert_eq!(
            segments.iter().map(|s| s.modifiers).collect::<Vec<_>>(),
            vec![
                egui::Modifiers::NONE,
                egui::Modifiers::CTRL,
                egui::Modifiers::NONE
            ]
        );
    }

    #[test]
    fn egui037_wheel_boundaries_and_sources_do_not_become_motion() {
        let events = [
            egui::TouchPhase::Start,
            egui::TouchPhase::Move,
            egui::TouchPhase::End,
            egui::TouchPhase::Cancel,
        ]
        .into_iter()
        .map(|phase| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 2.0),
            modifiers: egui::Modifiers::NONE,
            phase,
            source: egui::MouseWheelSource::Unknown,
        })
        .collect();
        let segments = remaining_wheel_inputs(&input(events, egui::Modifiers::NONE), options());
        assert_eq!(segments.len(), 4);
        assert_eq!(
            segments.iter().map(|s| s.delta.y).collect::<Vec<_>>(),
            vec![0.0, 26.0, 0.0, 0.0]
        );
    }

    #[test]
    fn egui037_wheel_consumption_cannot_resurrect_from_raw_events() {
        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput {
            events: vec![
                egui::Event::Copy,
                wheel(
                    egui::MouseWheelUnit::Point,
                    egui::vec2(0.0, 3.0),
                    egui::Modifiers::NONE,
                ),
            ],
            ..Default::default()
        });
        assert_eq!(
            ctx.input(|i| remaining_wheel_inputs(i, options()))[0]
                .delta
                .y,
            3.0
        );
        assert!(ctx.input(|input| input.smooth_scroll_delta.y > 0.0));

        consume_popup_wheel_input(&ctx);
        consume_popup_wheel_input(&ctx);

        ctx.input(|input| {
            assert!(remaining_wheel_inputs(input, options()).is_empty());
            assert_eq!(input.smooth_scroll_delta, egui::Vec2::ZERO);
            assert!(matches!(input.events.as_slice(), [egui::Event::Copy]));
            assert!(
                input
                    .raw
                    .events
                    .iter()
                    .any(|event| matches!(event, egui::Event::MouseWheel { .. }))
            );
            assert_eq!(input.modifiers, egui::Modifiers::NONE);
        });
        crate::egui_output::discard_headless_output(ctx.end_pass());
    }

    #[test]
    fn egui037_wheel_selective_consumer_preserves_ctrl_route_and_source_boundaries() {
        let ctx = egui::Context::default();
        let event = |modifiers, source| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 1.0),
            modifiers,
            phase: egui::TouchPhase::Move,
            source,
        };
        ctx.begin_pass(egui::RawInput {
            events: vec![
                event(egui::Modifiers::NONE, egui::MouseWheelSource::Wheel),
                event(egui::Modifiers::CTRL, egui::MouseWheelSource::Wheel),
                event(egui::Modifiers::CTRL, egui::MouseWheelSource::Momentum),
                egui::Event::Copy,
            ],
            ..Default::default()
        });
        let options = ctx.options(|options| options.input_options);
        consume_remaining_wheel_inputs(&ctx, |input| !input.modifiers.ctrl);
        let remaining = ctx.input(|input| remaining_wheel_inputs(input, options));
        assert_eq!(remaining.len(), 2);
        assert!(remaining.iter().all(|input| input.modifiers.ctrl));
        assert_eq!(remaining[0].source, egui::MouseWheelSource::Wheel);
        assert_eq!(remaining[1].source, egui::MouseWheelSource::Momentum);
        assert!(
            remaining
                .iter()
                .all(|input| input.delta.y == options.line_scroll_speed)
        );
        assert_eq!(
            ctx.input(|input| input.smooth_scroll_delta),
            egui::Vec2::ZERO
        );
        consume_remaining_wheel_inputs(&ctx, |input| input.modifiers.ctrl);
        assert!(
            ctx.input(|input| remaining_wheel_inputs(input, options))
                .is_empty()
        );
        assert!(ctx.input(|input| matches!(input.events.as_slice(), [egui::Event::Copy])));
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn egui037_wheel_interval_claim_keeps_later_equal_plain_event_and_identity() {
        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput {
            events: vec![
                wheel(
                    egui::MouseWheelUnit::Point,
                    egui::vec2(0.0, -4.0),
                    egui::Modifiers::NONE,
                ),
                wheel(
                    egui::MouseWheelUnit::Point,
                    egui::vec2(0.0, 2.0),
                    egui::Modifiers::CTRL,
                ),
                wheel(
                    egui::MouseWheelUnit::Point,
                    egui::vec2(0.0, -4.0),
                    egui::Modifiers::NONE,
                ),
            ],
            ..Default::default()
        });
        let segments = ctx.input(|input| remaining_wheel_segments(input, options()));
        assert_eq!(segments.len(), 3);
        assert_eq!(segments[0].last_raw_ordinal, Some(0));
        assert_eq!(segments[2].last_raw_ordinal, Some(2));
        consume_wheel_segment(&ctx, segments[0]);
        let remaining = ctx.input(|input| remaining_wheel_segments(input, options()));
        assert_eq!(remaining.len(), 2);
        assert_eq!(remaining[1].last_raw_ordinal, Some(2));
        consume_wheel_segment(&ctx, segments[1]);
        assert_eq!(
            ctx.input(|input| remaining_wheel_segments(input, options())),
            vec![segments[2]]
        );
        consume_wheel_segment(&ctx, segments[2]);
        assert!(
            ctx.input(|input| remaining_wheel_segments(input, options()))
                .is_empty()
        );
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn egui037_wheel_shift_owner_preserves_every_plain_ctrl_identity() {
        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput {
            events: vec![
                wheel(
                    egui::MouseWheelUnit::Point,
                    egui::vec2(0.0, 2.0),
                    egui::Modifiers::SHIFT,
                ),
                wheel(
                    egui::MouseWheelUnit::Point,
                    egui::vec2(0.0, -4.0),
                    egui::Modifiers::NONE,
                ),
                wheel(
                    egui::MouseWheelUnit::Point,
                    egui::vec2(0.0, 2.0),
                    egui::Modifiers::CTRL,
                ),
                wheel(
                    egui::MouseWheelUnit::Point,
                    egui::vec2(0.0, 2.0),
                    egui::Modifiers::SHIFT,
                ),
                wheel(
                    egui::MouseWheelUnit::Point,
                    egui::vec2(0.0, -4.0),
                    egui::Modifiers::NONE,
                ),
            ],
            ..Default::default()
        });
        consume_remaining_wheel_inputs(&ctx, |wheel| wheel.modifiers.shift);
        let segments = ctx.input(|input| remaining_wheel_segments(input, options()));
        assert_eq!(
            segments
                .iter()
                .map(|segment| segment.last_raw_ordinal)
                .collect::<Vec<_>>(),
            vec![Some(1), Some(2), Some(4)]
        );
        assert_eq!(
            segments
                .iter()
                .map(|segment| segment.input.delta.y)
                .collect::<Vec<_>>(),
            vec![-4.0, 2.0, -4.0]
        );
        consume_popup_wheel_input(&ctx);
        assert!(
            ctx.input(|input| remaining_wheel_segments(input, options()))
                .is_empty(),
            "whole-stream front owner leaves no projection to revive from raw identity data"
        );
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn raw_wheel_owners_end_scroll_and_zoom_tails_and_accept_fresh_wheel() {
        for owner in 0..3 {
            for modifiers in [egui::Modifiers::NONE, egui::Modifiers::CTRL] {
                let ctx = egui::Context::default();
                let mut deliveries = 0;
                for pass in 0..5 {
                    let events = if pass == 0 || pass == 3 {
                        vec![wheel(
                            egui::MouseWheelUnit::Line,
                            egui::vec2(0.0, -1.0),
                            modifiers,
                        )]
                    } else {
                        vec![]
                    };
                    let output = ctx.run_ui(smoothing_input(pass, events), |_| {
                        if pass == 0 || pass == 3 {
                            let options = ctx.options(|o| o.input_options);
                            let segments = ctx.input(|i| remaining_wheel_segments(i, options));
                            assert_eq!(segments.len(), 1);
                            assert_eq!(segments[0].input.delta.y, -options.line_scroll_speed);
                            deliveries += 1;
                            match owner {
                                0 => consume_wheel_segment(&ctx, segments[0]),
                                1 => consume_remaining_wheel_inputs(&ctx, |_| true),
                                _ => consume_raw_wheel_input(&ctx),
                            }
                        } else {
                            ctx.input(|i| {
                                assert_eq!(i.smooth_scroll_delta, egui::Vec2::ZERO);
                                assert_eq!(i.zoom_delta(), 1.0);
                                assert!(i.events.is_empty());
                            });
                        }
                    });
                    output.drop_without_applying_deltas();
                }
                assert_eq!(deliveries, 2);
            }
        }
    }

    #[test]
    fn zero_consumption_preserves_tail_for_rejected_stale_and_empty_raw_owners() {
        for owner in 0..3 {
            let ctx = egui::Context::default();
            let mut stale = None;
            let output = ctx.run_ui(
                smoothing_input(
                    0,
                    vec![wheel(
                        egui::MouseWheelUnit::Line,
                        egui::vec2(0.0, -1.0),
                        egui::Modifiers::NONE,
                    )],
                ),
                |_| {
                    let options = ctx.options(|o| o.input_options);
                    stale = Some(ctx.input(|i| remaining_wheel_segments(i, options))[0]);
                    consume_remaining_wheel_inputs(&ctx, |_| false);
                    assert!(ctx.input(|i| i.smooth_scroll_delta.y < 0.0));
                    // Front UI removes the events without ending its smoothing.
                    consume_popup_wheel_input(&ctx);
                },
            );
            output.drop_without_applying_deltas();
            for pass in 1..=2 {
                let output = ctx.run_ui(smoothing_input(pass, vec![]), |_| {
                    assert!(ctx.input(|i| i.smooth_scroll_delta.y < 0.0));
                    match owner {
                        0 => consume_wheel_segment(&ctx, stale.unwrap()),
                        1 => consume_remaining_wheel_inputs(&ctx, |_| true),
                        _ => consume_raw_wheel_input(&ctx),
                    }
                });
                output.drop_without_applying_deltas();
            }
        }
    }

    #[test]
    fn mixed_raw_routes_preserve_tail_until_the_final_owner_consumes() {
        let ctx = egui::Context::default();
        let output = ctx.run_ui(
            smoothing_input(
                0,
                vec![
                    wheel(
                        egui::MouseWheelUnit::Line,
                        egui::vec2(0.0, -1.0),
                        egui::Modifiers::NONE,
                    ),
                    wheel(
                        egui::MouseWheelUnit::Line,
                        egui::vec2(0.0, -1.0),
                        egui::Modifiers::CTRL,
                    ),
                ],
            ),
            |_| {
                consume_remaining_wheel_inputs(&ctx, |wheel| !wheel.modifiers.ctrl);
                // The music timeline's Ctrl route has not claimed its event yet.
                assert_eq!(ctx.input(|i| remaining_wheel_inputs(i, options())).len(), 1);
            },
        );
        output.drop_without_applying_deltas();
        let output = ctx.run_ui(smoothing_input(1, vec![]), |_| {
            assert_ne!(ctx.input(|i| i.zoom_delta()), 1.0);
        });
        output.drop_without_applying_deltas();
        let output = ctx.run_ui(
            smoothing_input(
                2,
                vec![
                    wheel(
                        egui::MouseWheelUnit::Line,
                        egui::vec2(0.0, -1.0),
                        egui::Modifiers::NONE,
                    ),
                    wheel(
                        egui::MouseWheelUnit::Line,
                        egui::vec2(0.0, -1.0),
                        egui::Modifiers::CTRL,
                    ),
                ],
            ),
            |_| {
                consume_remaining_wheel_inputs(&ctx, |wheel| !wheel.modifiers.ctrl);
                consume_remaining_wheel_inputs(&ctx, |wheel| wheel.modifiers.ctrl);
            },
        );
        output.drop_without_applying_deltas();
        let output = ctx.run_ui(smoothing_input(3, vec![]), |_| {
            ctx.input(|i| {
                assert_eq!(i.smooth_scroll_delta, egui::Vec2::ZERO);
                assert_eq!(i.zoom_delta(), 1.0);
            });
        });
        output.drop_without_applying_deltas();
    }

    #[test]
    fn popup_consumer_clears_current_delta_on_empty_passes_without_ending_tail() {
        let ctx = egui::Context::default();
        for pass in 0..4 {
            let events = if pass == 0 {
                vec![wheel(
                    egui::MouseWheelUnit::Line,
                    egui::vec2(0.0, -1.0),
                    egui::Modifiers::NONE,
                )]
            } else {
                vec![]
            };
            let output = ctx.run_ui(smoothing_input(pass, events), |_| {
                assert!(ctx.input(|i| i.smooth_scroll_delta.y < 0.0));
                consume_popup_wheel_input(&ctx);
                assert_eq!(ctx.input(|i| i.smooth_scroll_delta), egui::Vec2::ZERO);
            });
            output.drop_without_applying_deltas();
        }
    }
}
