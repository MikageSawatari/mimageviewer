//! Press geometry goes through real input processing and the previous pass's widgets.

use crate::{
    Context, Event, Id, InteractionSnapshot, Key, Modifiers, PointerButton, Pos2, RawInput, Rect,
    Response, Sense, TouchDeviceId, TouchId, TouchPhase, ViewportBuilder, ViewportId, pos2,
};

type Witness = (Pos2, PointerButton, bool, Option<Id>, bool);

struct ResponseFacts {
    clicked_by: [bool; crate::NUM_POINTER_BUTTONS],
    secondary_clicked: bool,
    pointer_button_down_on: bool,
    drag_started: bool,
    dragged: bool,
}

struct PassFacts {
    witnesses: Vec<Witness>,
    snapshot: InteractionSnapshot,
    click_candidate: Option<Id>,
    drag_candidate: Option<Id>,
    responses: [ResponseFacts; 2],
}

fn id(index: usize) -> Id {
    Id::unique(("press_position", index))
}

fn rect(index: usize) -> Rect {
    let x = 20.0 + index as f32 * 80.0;
    Rect::from_min_max(pos2(x, 20.0), pos2(x + 80.0, 100.0))
}

fn point(index: usize) -> Pos2 {
    // Cross the boundary while staying below the normal six-point click distance.
    pos2(if index == 0 { 98.0 } else { 102.0 }, 50.0)
}

fn button(index: usize, button: PointerButton, pressed: bool) -> Event {
    Event::PointerButton {
        pos: point(index),
        button,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

fn input(time: f64, events: Vec<Event>) -> RawInput {
    RawInput {
        screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(300.0, 200.0))),
        time: Some(time),
        focused: true,
        events,
        ..Default::default()
    }
}

fn facts(ctx: &Context, responses: [Response; 2]) -> PassFacts {
    let (click_candidate, drag_candidate) = ctx.memory(|memory| {
        let interaction = memory.interaction();
        (
            interaction.potential_click_id,
            interaction.potential_drag_id,
        )
    });
    PassFacts {
        witnesses: ctx.pointer_button_targets(),
        snapshot: ctx.interaction_snapshot(Clone::clone),
        click_candidate,
        drag_candidate,
        // clicked_by / secondary_clicked read Context's current viewport input.
        // Resolve them while this pass is active, not after end_pass has popped
        // the child viewport or a later pass has replaced the button events.
        responses: responses.map(|response| ResponseFacts {
            clicked_by: [
                PointerButton::Primary,
                PointerButton::Secondary,
                PointerButton::Middle,
                PointerButton::Extra1,
                PointerButton::Extra2,
            ]
            .map(|button| response.clicked_by(button)),
            secondary_clicked: response.secondary_clicked(),
            pointer_button_down_on: response.is_pointer_button_down_on(),
            drag_started: response.drag_started(),
            dragged: response.dragged(),
        }),
    }
}

fn run(ctx: &Context, raw: RawInput, sense: Sense, child: Option<ViewportId>) -> PassFacts {
    let mut observed = None;
    let viewport_id = raw.viewport_id;
    ctx.run_ui(raw, |ui| {
        assert_eq!(ui.ctx().viewport_id(), viewport_id);
        if let Some(child) = child {
            ui.ctx()
                .show_viewport_deferred(child, ViewportBuilder::default(), |_, _| {});
        }
        let responses = [
            ui.interact(rect(0), id(0), sense),
            ui.interact(rect(1), id(1), sense),
        ];
        observed = Some(facts(ui.ctx(), responses));
    })
    .drop_without_applying_deltas();
    observed.unwrap()
}

fn frame(ctx: &Context, time: f64, events: Vec<Event>, sense: Sense) -> PassFacts {
    run(ctx, input(time, events), sense, None)
}

fn assert_clicked(facts: &PassFacts, owner: usize, button: PointerButton) {
    assert_eq!(facts.snapshot.clicked, Some(id(owner)));
    assert!(facts.responses[owner].clicked_by[button as usize]);
    assert!(!facts.responses[1 - owner].clicked_by[button as usize]);
}

#[test]
fn boundary_move_in_press_pass_keeps_click_on_pressed_side_in_both_directions() {
    for owner in 0..2 {
        let ctx = Context::default();
        frame(&ctx, 0.9, vec![], Sense::click());
        let pressed = frame(
            &ctx,
            1.0,
            vec![
                button(owner, PointerButton::Primary, true),
                Event::PointerMoved(point(1 - owner)),
            ],
            Sense::click(),
        );
        assert_eq!(ctx.pointer_latest_pos(), Some(point(1 - owner)));
        assert_eq!(pressed.witnesses.len(), 1);
        assert_eq!(pressed.witnesses[0].0, point(owner));
        assert_eq!(pressed.witnesses[0].3, Some(id(owner)));
        assert_eq!(pressed.click_candidate, pressed.witnesses[0].3);
        assert!(pressed.responses[owner].pointer_button_down_on);
        assert!(!pressed.responses[1 - owner].pointer_button_down_on);
        let released = frame(
            &ctx,
            1.01,
            vec![button(1 - owner, PointerButton::Primary, false)],
            Sense::click(),
        );
        assert_eq!(released.witnesses[0].3, Some(id(owner)));
        assert_clicked(&released, owner, PointerButton::Primary);
    }
}

#[test]
fn boundary_move_in_press_pass_starts_drag_on_pressed_side_in_both_directions() {
    for owner in 0..2 {
        let ctx = Context::default();
        frame(&ctx, 0.9, vec![], Sense::click_and_drag());
        let pressed = frame(
            &ctx,
            1.0,
            vec![
                button(owner, PointerButton::Primary, true),
                Event::PointerMoved(point(1 - owner)),
            ],
            Sense::click_and_drag(),
        );
        assert_eq!(pressed.witnesses[0].3, Some(id(owner)));
        assert_eq!(pressed.drag_candidate, pressed.witnesses[0].3);
        assert_eq!(pressed.snapshot.drag_started, Some(id(owner)));
        assert_eq!(pressed.snapshot.dragged, Some(id(owner)));
        assert!(pressed.responses[owner].drag_started);
        assert!(!pressed.responses[1 - owner].dragged);
        let released = frame(
            &ctx,
            1.01,
            vec![button(1 - owner, PointerButton::Primary, false)],
            Sense::click_and_drag(),
        );
        assert_eq!(released.snapshot.drag_stopped, Some(id(owner)));
        assert_eq!(released.snapshot.drag_stopped_pos, Some(point(1 - owner)));
        assert_eq!(released.snapshot.dragged, None);
    }
}

#[test]
fn secondary_press_keeps_a_primary_capture_from_the_previous_pass() {
    let ctx = Context::default();
    frame(&ctx, 0.9, vec![], Sense::click());
    frame(
        &ctx,
        1.0,
        vec![button(0, PointerButton::Primary, true)],
        Sense::click(),
    );
    let secondary = frame(
        &ctx,
        1.01,
        vec![button(1, PointerButton::Secondary, true)],
        Sense::click(),
    );
    assert_eq!(secondary.witnesses[0].3, Some(id(0)));
    assert_eq!(secondary.click_candidate, secondary.witnesses[0].3);
    assert!(ctx.input(|i| i.pointer.primary_down() && i.pointer.secondary_down()));
    let released = frame(
        &ctx,
        1.02,
        vec![button(1, PointerButton::Secondary, false)],
        Sense::click(),
    );
    assert_clicked(&released, 0, PointerButton::Secondary);
    assert_eq!(released.click_candidate, None);
    assert!(ctx.input(|i| i.pointer.primary_down()));
}

#[test]
fn two_presses_in_one_pass_consume_hits_in_order_and_preserve_capture_rules() {
    for release_between in [false, true] {
        let ctx = Context::default();
        frame(&ctx, 0.9, vec![], Sense::click());
        let owner = usize::from(release_between);
        let mut events = vec![button(0, PointerButton::Primary, true)];
        if release_between {
            events.push(button(0, PointerButton::Primary, false));
        }
        events.push(button(1, PointerButton::Secondary, true));
        events.push(Event::PointerMoved(point(1 - owner)));
        let pressed = frame(&ctx, 1.0, events, Sense::click());
        assert_eq!(pressed.witnesses.len(), if release_between { 3 } else { 2 });
        assert_eq!(pressed.witnesses[0].3, Some(id(0)));
        assert_eq!(pressed.witnesses.last().unwrap().3, Some(id(owner)));
        assert_eq!(pressed.click_candidate, Some(id(owner)));
        let released = frame(
            &ctx,
            1.01,
            vec![button(0, PointerButton::Secondary, false)],
            Sense::click(),
        );
        assert_clicked(&released, owner, PointerButton::Secondary);
    }
}

fn escape() -> Event {
    Event::Key {
        key: Key::Escape,
        physical_key: Some(Key::Escape),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn escape_and_fresh_press_use_new_drag_geometry_without_reviving_the_old_candidate() {
    for sense in [Sense::drag(), Sense::click_and_drag()] {
        let ctx = Context::default();
        frame(&ctx, 0.9, vec![], sense);
        let old = frame(
            &ctx,
            1.0,
            vec![button(0, PointerButton::Primary, true)],
            sense,
        );
        assert_eq!(old.drag_candidate, Some(id(0)));
        let fresh = frame(
            &ctx,
            1.01,
            vec![
                escape(),
                button(1, PointerButton::Secondary, true),
                Event::PointerMoved(point(0)),
            ],
            sense,
        );
        assert_eq!(fresh.drag_candidate, Some(id(1)));
        assert_eq!(fresh.snapshot.drag_started, Some(id(1)));
        assert_eq!(fresh.snapshot.dragged, Some(id(1)));
        assert_eq!(fresh.snapshot.drag_stopped, old.snapshot.dragged);
        assert_eq!(fresh.snapshot.drag_stopped_pos, None);
        // Escape clears only the drag candidate. Existing click ownership survives.
        let click_owner = sense.senses_click().then_some(id(0));
        assert_eq!(fresh.click_candidate, click_owner);
        assert_eq!(fresh.witnesses[0].3, click_owner);
    }
}

#[test]
fn touch_boundary_move_keeps_long_touch_context_menu_on_pressed_side() {
    let ctx = Context::default();
    frame(&ctx, 0.9, vec![], Sense::click());
    let pressed = frame(
        &ctx,
        1.0,
        vec![
            Event::Touch {
                device_id: TouchDeviceId(1),
                id: TouchId(1),
                phase: TouchPhase::Start,
                pos: point(0),
                force: None,
            },
            button(0, PointerButton::Primary, true),
            Event::PointerMoved(point(1)),
        ],
        Sense::click(),
    );
    assert_eq!(pressed.witnesses[0].3, Some(id(0)));
    assert_eq!(pressed.click_candidate, pressed.witnesses[0].3);
    let held = frame(&ctx, 2.0, vec![], Sense::click());
    assert!(ctx.input(|i| i.is_long_touch()));
    assert_eq!(held.snapshot.long_touched, Some(id(0)));
    assert!(held.responses[0].secondary_clicked);
    assert!(!held.responses[1].secondary_clicked);
    assert_eq!(held.click_candidate, None);
    assert_eq!(held.drag_candidate, None);
    let after = frame(&ctx, 2.01, vec![], Sense::click());
    assert_eq!(after.snapshot.long_touched, None);
}

#[test]
fn discarded_second_pass_does_not_accumulate_or_replay_press_hits() {
    let ctx = Context::default();
    frame(&ctx, 0.9, vec![], Sense::click());
    let mut passes = Vec::new();
    ctx.run_ui(
        input(
            1.0,
            vec![
                button(0, PointerButton::Primary, true),
                Event::PointerMoved(point(1)),
            ],
        ),
        |ui| {
            let responses = [
                ui.interact(rect(0), id(0), Sense::click()),
                ui.interact(rect(1), id(1), Sense::click()),
            ];
            passes.push(facts(ui.ctx(), responses));
            if ui.ctx().current_pass_index() == 0 {
                ui.ctx()
                    .request_discard("exercise press hits in two passes");
            }
        },
    )
    .drop_without_applying_deltas();
    assert_eq!(passes.len(), 2);
    assert_eq!(passes[0].witnesses.len(), 1);
    assert_eq!(passes[0].witnesses[0].3, Some(id(0)));
    assert!(passes[1].witnesses.is_empty());
    assert!(
        passes
            .iter()
            .all(|pass| pass.click_candidate == Some(id(0)))
    );
    let released = frame(
        &ctx,
        1.01,
        vec![button(1, PointerButton::Primary, false)],
        Sense::click(),
    );
    assert_clicked(&released, 0, PointerButton::Primary);
}

#[test]
fn parent_and_child_viewports_keep_press_hits_and_capture_separate() {
    let ctx = Context::default();
    ctx.set_embed_viewports(false);
    let child = ViewportId::from_hash_of("press-position-child");
    let root_pass = |time, events| run(&ctx, input(time, events), Sense::click(), Some(child));
    let child_pass = |time, events| {
        let mut raw = input(time, events);
        raw.viewport_id = child;
        raw.viewports.entry(child).or_default().parent = Some(ViewportId::ROOT);
        run(&ctx, raw, Sense::click(), None)
    };
    // Read stored state by viewport ID, without advancing a pass that could
    // clear witnesses/clicks or repair a corrupted capture before we inspect it.
    let live_state = |viewport_id| {
        ctx.read(|inner| {
            let viewport = inner.viewports.get(&viewport_id).unwrap();
            let interaction = inner.memory.interactions.get(&viewport_id).unwrap();
            let snapshot = &viewport.interact_widgets;
            (
                viewport.pointer_button_targets.clone(),
                (
                    interaction.potential_click_id,
                    interaction.potential_drag_id,
                ),
                (
                    snapshot.clicked,
                    snapshot.long_touched,
                    snapshot.drag_started,
                    snapshot.dragged,
                    snapshot.drag_stopped,
                    snapshot.drag_stopped_pos,
                ),
                (
                    viewport.hits.click.map(|widget| widget.id),
                    viewport.hits.drag.map(|widget| widget.id),
                ),
                (
                    viewport.input.pointer.primary_down(),
                    viewport.input.pointer.secondary_down(),
                ),
            )
        })
    };
    root_pass(0.9, vec![]);
    child_pass(0.9, vec![]);
    let root = root_pass(
        1.0,
        vec![
            button(0, PointerButton::Primary, true),
            Event::PointerMoved(point(1)),
        ],
    );
    let root_before_child_press = live_state(ViewportId::ROOT);
    let child_pressed = child_pass(
        1.0,
        vec![
            button(1, PointerButton::Secondary, true),
            Event::PointerMoved(point(0)),
        ],
    );
    assert_eq!(live_state(ViewportId::ROOT), root_before_child_press);
    assert_eq!(root.witnesses[0].3, Some(id(0)));
    assert_eq!(root.click_candidate, Some(id(0)));
    assert_eq!(child_pressed.witnesses[0].3, Some(id(1)));
    assert_eq!(child_pressed.click_candidate, Some(id(1)));
    let child_before_root_release = live_state(child);
    let root_released = root_pass(1.01, vec![button(1, PointerButton::Primary, false)]);
    assert_eq!(live_state(child), child_before_root_release);
    assert_eq!(root_released.witnesses.len(), 1);
    assert_eq!(root_released.witnesses[0].3, Some(id(0)));
    assert_clicked(&root_released, 0, PointerButton::Primary);
    assert!(!root_released.responses[0].clicked_by[PointerButton::Secondary as usize]);
    let root_before_child_release = live_state(ViewportId::ROOT);
    let child_released = child_pass(1.01, vec![button(0, PointerButton::Secondary, false)]);
    assert_eq!(child_released.witnesses.len(), 1);
    assert_eq!(child_released.witnesses[0].3, Some(id(1)));
    assert_clicked(&child_released, 1, PointerButton::Secondary);
    assert!(!child_released.responses[1].clicked_by[PointerButton::Primary as usize]);
    assert_eq!(live_state(ViewportId::ROOT), root_before_child_release);
}

#[test]
fn focus_loss_retains_the_existing_witness_and_aggregate_capture_difference() {
    // This pre-existing ownership difference is deliberately outside stage 2 (§5.5).
    let ctx = Context::default();
    frame(&ctx, 0.9, vec![], Sense::click());
    frame(
        &ctx,
        1.0,
        vec![button(0, PointerButton::Primary, true)],
        Sense::click(),
    );
    let mut raw = input(
        1.01,
        vec![
            Event::WindowFocused(false),
            button(1, PointerButton::Secondary, true),
        ],
    );
    raw.focused = false;
    let focus_lost = run(&ctx, raw, Sense::click(), None);
    assert_eq!(focus_lost.witnesses[0].3, Some(id(1)));
    assert_eq!(focus_lost.click_candidate, Some(id(0)));
    assert!(focus_lost.responses[0].pointer_button_down_on);
    assert!(!focus_lost.responses[1].pointer_button_down_on);
}

/// Section 1.1430: every button keeps its own clicks, double clicks and drags,
/// and a release of a button that is not down never borrows a held button's press.
#[test]
fn only_a_held_buttons_own_release_counts_as_a_click_for_every_button() {
    let buttons = [
        PointerButton::Primary,
        PointerButton::Secondary,
        PointerButton::Middle,
        PointerButton::Extra1,
        PointerButton::Extra2,
    ];
    let count = |ctx: &Context, held: PointerButton| {
        ctx.input(|i| {
            i.pointer
                .released_buttons_with_click_counts()
                .map(|(button, count)| {
                    assert_eq!(button, held);
                    count.map(|(_, count)| count)
                })
                .collect::<Vec<_>>()
        })
    };
    for held in buttons {
        // Two clicks in a row: a click, then a double click.
        let ctx = Context::default();
        frame(&ctx, 0.9, vec![], Sense::click_and_drag());
        for (time, clicks) in [(1.0, 1), (1.1, 2)] {
            frame(&ctx, time, vec![button(0, held, true)], Sense::click());
            let released = frame(
                &ctx,
                time + 0.01,
                vec![button(0, held, false)],
                Sense::click(),
            );
            assert_clicked(&released, 0, held);
            assert_eq!(count(&ctx, held), [Some(clicks)], "{held:?}");
        }

        // Too far for a click: the release ends a drag instead.
        let ctx = Context::default();
        frame(&ctx, 0.9, vec![], Sense::click_and_drag());
        frame(
            &ctx,
            1.0,
            vec![button(0, held, true)],
            Sense::click_and_drag(),
        );
        let dragged = frame(
            &ctx,
            1.01,
            vec![Event::PointerMoved(pos2(40.0, 50.0))],
            Sense::click_and_drag(),
        );
        assert!(dragged.responses[0].dragged, "{held:?}");
        let released = frame(
            &ctx,
            1.02,
            vec![Event::PointerButton {
                pos: pos2(40.0, 50.0),
                button: held,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
            Sense::click_and_drag(),
        );
        assert_eq!(released.snapshot.drag_stopped, Some(id(0)), "{held:?}");
        assert_eq!(count(&ctx, held), [None], "{held:?}");

        for stray in buttons.into_iter().filter(|button| *button != held) {
            let ctx = Context::default();
            frame(&ctx, 0.9, vec![], Sense::click());
            frame(&ctx, 1.0, vec![button(0, held, true)], Sense::click());
            let released = frame(&ctx, 1.01, vec![button(0, stray, false)], Sense::click());
            assert_eq!(released.snapshot.clicked, None, "{held:?} {stray:?}");
            assert_eq!(count(&ctx, stray), [None], "{held:?} {stray:?}");
            assert!(ctx.input(|i| i.pointer.button_down(held)));

            // Both really held: releasing one of them is still its click.
            let ctx = Context::default();
            frame(&ctx, 0.9, vec![], Sense::click());
            frame(
                &ctx,
                1.0,
                vec![button(0, held, true), button(0, stray, true)],
                Sense::click(),
            );
            let released = frame(&ctx, 1.01, vec![button(0, stray, false)], Sense::click());
            assert_clicked(&released, 0, stray);
        }
    }
}

/// Section 1.1430: a second release in the same frame is not another click. The
/// genuine click keeps the number it always had: 2 right after an earlier click,
/// 1 once the double-click delay has passed.
#[test]
fn a_repeated_release_does_not_count_as_another_click() {
    let primary = PointerButton::Primary;
    for (next, clicks) in [(1.02, 2), (2.0, 1)] {
        let ctx = Context::default();
        frame(&ctx, 0.9, vec![], Sense::click());
        frame(&ctx, 1.0, vec![button(0, primary, true)], Sense::click());
        frame(&ctx, 1.01, vec![button(0, primary, false)], Sense::click());
        let clicked = frame(
            &ctx,
            next,
            vec![
                button(0, primary, true),
                button(0, primary, false),
                button(0, primary, false),
            ],
            Sense::click(),
        );
        assert_clicked(&clicked, 0, primary);
        let counts = ctx.input(|i| {
            i.pointer
                .released_buttons_with_click_counts()
                .map(|(_, click)| click.map(|(_, count)| count))
                .collect::<Vec<_>>()
        });
        assert_eq!(counts, [Some(clicks), None], "next click at {next}");
    }
}
