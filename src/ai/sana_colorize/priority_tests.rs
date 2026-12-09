//! Subscription owners are shared with jobs, while only live tickets vote.
use super::*;

#[test]
fn ai_colorize_diagnostic_owner_never_changes_scheduling_priority_or_display_order() {
    let owner = SubscriptionPriority::diagnostic_owner();
    for priority in [Priority::Display, Priority::Background, Priority::Display] {
        assert!(!owner.set(priority));
        assert_eq!(owner.get(), Priority::Background);
        assert_eq!(owner.display_order(), 0);
    }
}

#[test]
fn ai_colorize_pick_perf_counts_live_requests_not_coalesced_subscribers() {
    let h = Harness::new(false);
    let running = h.begin(150);
    let background1 = h.submit(151, Priority::Background);
    let display = h.submit(152, Priority::Display);
    let joined = h.submit(152, Priority::Background);
    let background2 = h.submit(153, Priority::Background);
    let abandoned = h.submit(154, Priority::Display);
    drop(abandoned);
    let newest = h.submit(155, Priority::Display);
    {
        let mut state = h.service.shared.state.lock().unwrap();
        let (request, priority, counts) = pop_next(&mut state, true).unwrap();
        assert_eq!(request.id, newest.request_id);
        assert_eq!(priority, Priority::Display);
        assert_eq!(
            counts,
            Some((1, 2)),
            "exclude selected, dead tickets and duplicate subscribers"
        );
        // The running fake inference is gated. Restore the selected tail so
        // the real worker subsequently exercises this exact queue as well.
        state.queued.push_back(request);
    }
    h.finish(&running);
    for (value, ticket) in [
        (155, &newest),
        (152, &display),
        (151, &background1),
        (153, &background2),
    ] {
        h.expect(Event::Started(value));
        h.finish(ticket);
    }
    assert!(Arc::ptr_eq(&ready(&display), &ready(&joined)));
}

#[test]
fn sana_colorize_demoted_pages_follow_current_display_in_original_fifo() {
    let h = Harness::new(false);
    let first = h.begin(1);
    let left = h.submit(2, Priority::Display);
    let right = h.submit(3, Priority::Display);
    let current = h.submit(4, Priority::Display);
    let background = h.submit(5, Priority::Background);
    assert!(left.priority().set(Priority::Background));
    assert!(right.priority().set(Priority::Background));
    h.finish(&first);
    for (value, ticket) in [(4, &current), (2, &left), (3, &right), (5, &background)] {
        h.expect(Event::Started(value));
        h.finish(ticket);
    }
}

#[test]
fn sana_colorize_same_key_subscribers_have_independent_priority_owners() {
    let h = Harness::new(false);
    let first = h.begin(10);
    let left_context = h.submit(11, Priority::Display);
    let right_context = h.submit(11, Priority::Display);
    assert_eq!(left_context.request_id, right_context.request_id);
    assert!(!left_context.priority().ptr_eq(right_context.priority()));
    let later = h.submit(12, Priority::Display);
    left_context.priority().set(Priority::Background);
    assert_eq!(right_context.priority().get(), Priority::Display);
    h.finish(&first);
    h.expect(Event::Started(12));
    h.finish(&later);
    h.expect(Event::Started(11));
    h.finish(&right_context);
    assert!(Arc::ptr_eq(&ready(&left_context), &ready(&right_context)));
}

#[test]
fn sana_colorize_all_live_display_owners_demoted_make_shared_request_background() {
    let h = Harness::new(false);
    let first = h.begin(13);
    let first_context = h.submit(14, Priority::Display);
    let second_context = h.submit(14, Priority::Display);
    let current = h.submit(15, Priority::Display);
    first_context.priority().set(Priority::Background);
    second_context.priority().set(Priority::Background);
    h.finish(&first);
    h.expect(Event::Started(15));
    h.finish(&current);
    h.expect(Event::Started(14));
    h.finish(&first_context);
    assert!(Arc::ptr_eq(&ready(&first_context), &ready(&second_context)));
}

#[test]
fn sana_colorize_last_display_ticket_drop_removes_its_vote_despite_retained_owner() {
    let h = Harness::new(false);
    let first = h.begin(20);
    let background = h.submit(21, Priority::Background);
    let display = h.submit(21, Priority::Display);
    let retained_owner = display.priority().clone();
    let current = h.submit(22, Priority::Display);
    drop(display);
    assert_eq!(retained_owner.get(), Priority::Display);
    h.finish(&first);
    h.expect(Event::Started(22));
    h.finish(&current);
    h.expect(Event::Started(21));
    h.finish(&background);
}

#[test]
fn sana_colorize_reupgrade_uses_newest_display_transition_order() {
    let h = Harness::new(false);
    let first = h.begin(30);
    let older = h.submit(31, Priority::Display);
    let newer = h.submit(32, Priority::Background);
    let displayed = h.submit(33, Priority::Display);
    older.priority().set(Priority::Background);
    older.priority().set(Priority::Display);
    newer.priority().set(Priority::Display);
    h.finish(&first);
    for (value, ticket) in [(32, &newer), (31, &older), (33, &displayed)] {
        h.expect(Event::Started(value));
        h.finish(ticket);
    }
}

#[test]
fn ai_colorize_display_order_changes_only_when_entering_display() {
    let h = Harness::new(false);
    for owner in [
        SubscriptionPriority::from(Priority::Background),
        h.service.priority_owner(Priority::Background),
    ] {
        assert_eq!(owner.display_order(), 0);
        assert!(!owner.set(Priority::Background));
        assert!(owner.set(Priority::Display));
        let first = owner.display_order();
        assert!(first > 0);
        let clone = owner.clone();
        assert_eq!(clone.display_order(), first);
        assert!(!clone.set(Priority::Display));
        assert_eq!(owner.display_order(), first);
        let other = SubscriptionPriority::from(Priority::Display);
        assert!(other.display_order() > first);
        assert!(owner.set(Priority::Background));
        assert_eq!(owner.display_order(), 0);
        assert!(clone.set(Priority::Display));
        assert!(owner.display_order() > other.display_order());
        let reentered = owner.display_order();
        assert!(!owner.set(Priority::Display));
        assert_eq!(owner.display_order(), reentered);
    }
}

fn display_unit_owner(h: &Harness, generation: u64, rank: usize) -> SubscriptionPriority {
    let owner = h.service.priority_owner(Priority::Background);
    assert!(owner.set_display(DisplayPriority { generation, rank }));
    owner
}

#[test]
fn ai_colorize_new_display_spread_precedes_old_display_before_layout_commit() {
    let h = Harness::new(false);
    let running = h.begin(200);
    let old_unit = next_display_generation();
    let old_first = h.submit(201, display_unit_owner(&h, old_unit, 0));
    let old_second = h.submit(202, display_unit_owner(&h, old_unit, 1));
    let new_unit = next_display_generation();
    let new_first = h.submit(203, display_unit_owner(&h, new_unit, 0));
    let new_second = h.submit(204, display_unit_owner(&h, new_unit, 1));
    // C/D are published, but the frame's post-layout commit has not demoted
    // A/B yet. Units sort newest first; within either unit reading order wins.
    assert!(!old_first.priority().set_display(DisplayPriority {
        generation: old_unit,
        rank: 9,
    }));
    assert_eq!(
        old_first.priority().display_priority().unwrap().generation,
        old_unit
    );
    assert_eq!(old_second.priority().get(), Priority::Display);
    h.finish(&running);
    for (value, ticket) in [
        (203, &new_first),
        (204, &new_second),
        (201, &old_first),
        (202, &old_second),
    ] {
        h.expect(Event::Started(value));
        h.finish(ticket);
    }
}

#[test]
fn ai_colorize_same_display_unit_reading_rank_wins_over_reverse_submit_and_batch_order() {
    let h = Harness::new(false);
    let running = h.begin(240);
    // Deliberately publish and promote the later page first, as a HashMap walk
    // may do. Neither queue insertion nor mutation order defines the rank.
    let second = h.submit(242, Priority::Background);
    let first = h.submit(241, Priority::Background);
    // Simulate separate incomplete units. Keeping these old Display values
    // would favor page 242 despite the completed unit's rank-zero page 241.
    first.priority().set_display(DisplayPriority {
        generation: next_display_generation(),
        rank: 0,
    });
    second.priority().set_display(DisplayPriority {
        generation: next_display_generation(),
        rank: 0,
    });
    let unit = next_display_generation();
    assert_eq!(
        h.service.set_subscription_priorities(&[
            (
                second.priority(),
                Some(DisplayPriority {
                    generation: unit,
                    rank: 1
                })
            ),
            (
                first.priority(),
                Some(DisplayPriority {
                    generation: unit,
                    rank: 0
                })
            ),
        ]),
        2
    );
    h.finish(&running);
    for (value, ticket) in [(241, &first), (242, &second)] {
        h.expect(Event::Started(value));
        h.finish(ticket);
    }
}

#[test]
fn ai_colorize_display_unit_value_is_stable_within_generation_and_replaced_by_new_unit() {
    let owner = SubscriptionPriority::from(Priority::Background);
    let first = DisplayPriority {
        generation: next_display_generation(),
        rank: 3,
    };
    assert!(owner.set_display(first));
    assert!(!owner.set_display(DisplayPriority {
        generation: first.generation,
        rank: 0
    }));
    assert_eq!(owner.display_priority(), Some(first));
    assert!(!owner.set(Priority::Display));
    assert_eq!(owner.display_priority(), Some(first));
    let next = DisplayPriority {
        generation: next_display_generation(),
        rank: 1,
    };
    assert!(owner.set_display(next));
    assert_eq!(owner.display_priority(), Some(next));
    assert!(
        !owner.set_display(first),
        "a late old generation cannot replace the new unit"
    );
    assert_eq!(owner.display_priority(), Some(next));
    assert!(owner.set(Priority::Background));
    assert!(owner.set_display(next));
    assert_eq!(owner.display_priority(), Some(next));
    let diagnostic = SubscriptionPriority::diagnostic_owner();
    assert!(!diagnostic.is_scheduling());
    assert!(!diagnostic.set_display(next));
    assert_eq!(diagnostic.display_priority(), None);
}

#[test]
fn ai_colorize_new_unit_reassigns_continuing_display_and_new_page_together() {
    let h = Harness::new(false);
    let running = h.begin(251);
    let old_generation = next_display_generation();
    let departed = h.submit(252, display_unit_owner(&h, old_generation, 0));
    let continuing = h.submit(253, display_unit_owner(&h, old_generation, 1));
    let added = h.submit(254, Priority::Background);
    let generation = next_display_generation();
    let continuing_value = DisplayPriority {
        generation,
        rank: 0,
    };
    let added_value = DisplayPriority {
        generation,
        rank: 1,
    };
    assert_eq!(
        h.service.set_subscription_priorities(&[
            (added.priority(), Some(added_value)),
            (departed.priority(), None),
            (continuing.priority(), Some(continuing_value)),
        ]),
        3
    );
    assert_eq!(
        continuing.priority().display_priority(),
        Some(continuing_value)
    );
    assert_eq!(added.priority().display_priority(), Some(added_value));
    assert_eq!(departed.priority().get(), Priority::Background);
    h.finish(&running);
    for (value, ticket) in [(253, &continuing), (254, &added), (252, &departed)] {
        h.expect(Event::Started(value));
        h.finish(ticket);
    }
}

#[test]
fn ai_colorize_batch_publish_holds_selection_boundary_until_all_unit_ranks_are_ready() {
    let h = Harness::new(false);
    let running = h.begin(248);
    let later = h.submit(250, Priority::Background);
    let earlier = h.submit(249, Priority::Background);
    let generation = next_display_generation();
    let later_value = DisplayPriority {
        generation,
        rank: 1,
    };
    let earlier_value = DisplayPriority {
        generation,
        rank: 0,
    };
    let mut inspected_partial = false;
    let changed = h.service.set_subscription_priorities_with(
        &[
            (later.priority(), Some(later_value)),
            (earlier.priority(), Some(earlier_value)),
        ],
        |index| {
            if index == 0 {
                inspected_partial = true;
                assert_eq!(later.priority().display_priority(), Some(later_value));
                assert_eq!(earlier.priority().display_priority(), None);
                assert!(
                    matches!(
                        h.service.shared.state.try_lock(),
                        Err(std::sync::TryLockError::WouldBlock)
                    ),
                    "the worker cannot select the partially published later rank"
                );
                // Let inference return while publication is still partial. Its
                // completion and next selection must wait for this same queue lock.
                h.commands.send(Command::Finish).unwrap();
            }
        },
    );
    assert!(inspected_partial);
    assert_eq!(changed, 2);
    ready(&running);
    h.expect(Event::Started(249));
    h.finish(&earlier);
    h.expect(Event::Started(250));
    h.finish(&later);
}

#[test]
fn ai_colorize_batch_publish_updates_unbound_jobs_without_scheduling_diagnostics() {
    let h = Harness::new(false);
    let owner = SubscriptionPriority::from(Priority::Background);
    let diagnostic = SubscriptionPriority::diagnostic_owner();
    let display = DisplayPriority {
        generation: next_display_generation(),
        rank: 0,
    };
    let updates = [(&owner, Some(display)), (&diagnostic, Some(display))];
    assert_eq!(h.service.set_subscription_priorities(&updates), 1);
    assert_eq!(owner.display_priority(), Some(display));
    assert!(
        owner.0.service.get().is_none(),
        "batch publication does not bind an unsubmitted job"
    );
    assert_eq!(diagnostic.display_priority(), None);
    assert_eq!(h.service.set_subscription_priorities(&updates), 0);
    assert_eq!(
        h.service
            .set_subscription_priorities(&[(&owner, None), (&diagnostic, None)]),
        1
    );
    assert_eq!(owner.get(), Priority::Background);
    assert_eq!(diagnostic.display_priority(), None);
}

#[test]
fn ai_colorize_shared_request_uses_best_live_unit_rank_and_ignores_dropped_vote() {
    let h = Harness::new(false);
    let running = h.begin(245);
    let old = next_display_generation();
    let competitor = h.submit(247, display_unit_owner(&h, next_display_generation(), 0));
    let later_rank = h.submit(246, display_unit_owner(&h, old, 2));
    let best_rank = h.submit(246, display_unit_owner(&h, old, 0));
    assert_eq!(later_rank.request_id, best_rank.request_id);
    let unit = next_display_generation();
    assert_eq!(
        h.service.set_subscription_priorities(&[
            (
                competitor.priority(),
                Some(DisplayPriority {
                    generation: unit,
                    rank: 1
                })
            ),
            (
                later_rank.priority(),
                Some(DisplayPriority {
                    generation: unit,
                    rank: 2
                })
            ),
            (
                best_rank.priority(),
                Some(DisplayPriority {
                    generation: unit,
                    rank: 0
                })
            ),
        ]),
        3
    );
    assert_eq!(
        best_rank.priority().display_priority(),
        Some(DisplayPriority {
            generation: unit,
            rank: 0
        })
    );
    // A newer rank in another context votes independently. Holding its owner
    // after dropping its ticket must not retain that vote.
    let dropped = h.submit(247, display_unit_owner(&h, next_display_generation(), 0));
    let retained = dropped.priority().clone();
    drop(dropped);
    h.finish(&running);
    h.expect(Event::Started(246));
    h.finish(&best_rank);
    h.expect(Event::Started(247));
    h.finish(&competitor);
    assert!(Arc::ptr_eq(&ready(&later_rank), &ready(&best_rank)));
    assert_eq!(retained.get(), Priority::Display);
}

#[test]
fn ai_colorize_coalesced_contexts_use_maximum_live_display_order() {
    let h = Harness::new(false);
    let running = h.begin(210);
    let old_context = h.submit(211, Priority::Display);
    let competitor = h.submit(212, Priority::Display);
    let new_context = h.submit(211, Priority::Display);
    assert_eq!(old_context.request_id, new_context.request_id);
    assert!(!old_context.priority().ptr_eq(new_context.priority()));
    assert!(old_context.priority().display_order() < competitor.priority().display_order());
    assert!(new_context.priority().display_order() > competitor.priority().display_order());
    h.finish(&running);
    h.expect(Event::Started(211));
    h.finish(&new_context);
    h.expect(Event::Started(212));
    h.finish(&competitor);
    assert!(Arc::ptr_eq(&ready(&old_context), &ready(&new_context)));
}

#[test]
fn ai_colorize_dropped_newest_display_subscriber_no_longer_votes_its_order() {
    let h = Harness::new(false);
    let running = h.begin(220);
    let old_context = h.submit(221, Priority::Display);
    let competitor = h.submit(222, Priority::Display);
    let new_context = h.submit(221, Priority::Display);
    let retained_owner = new_context.priority().clone();
    drop(new_context);
    assert!(retained_owner.display_order() > competitor.priority().display_order());
    h.finish(&running);
    h.expect(Event::Started(222));
    h.finish(&competitor);
    h.expect(Event::Started(221));
    h.finish(&old_context);
}

#[test]
fn ai_colorize_equal_display_order_preserves_submit_fifo() {
    let h = Harness::new(false);
    let running = h.begin(230);
    let owner = h.service.priority_owner(Priority::Display);
    let first = h.submit(231, owner.clone());
    let second = h.submit(232, owner);
    assert_eq!(
        first.priority().display_order(),
        second.priority().display_order()
    );
    h.finish(&running);
    for (value, ticket) in [(231, &first), (232, &second)] {
        h.expect(Event::Started(value));
        h.finish(ticket);
    }
}

#[test]
fn sana_colorize_job_owner_demotion_before_submit_is_retained_by_ticket_clones() {
    let h = Harness::new(false);
    let first = h.begin(40);
    let owner = h.service.priority_owner(Priority::Display);
    assert!(owner.set(Priority::Background));
    assert!(!owner.set(Priority::Background));
    let delayed = h.submit(41, owner.clone());
    let cloned = delayed.clone();
    assert!(owner.ptr_eq(delayed.priority()));
    assert!(owner.ptr_eq(cloned.priority()));
    assert_eq!(delayed.priority().get(), Priority::Background);
    let current = h.submit(42, Priority::Display);
    h.finish(&first);
    h.expect(Event::Started(42));
    h.finish(&current);
    h.expect(Event::Started(41));
    h.finish(&delayed);
    assert!(Arc::ptr_eq(&ready(&delayed), &ready(&cloned)));
    assert!(cloned.priority().set(Priority::Display));
    assert_eq!(owner.get(), Priority::Display);
}

#[test]
fn sana_colorize_retained_priority_does_not_keep_abandoned_queued_request_alive() {
    let h = Harness::new(false);
    let first = h.begin(50);
    let abandoned = h.submit(51, Priority::Display);
    let abandoned_id = abandoned.request_id;
    let retained_owner = abandoned.priority().clone();
    drop(abandoned);
    let replacement = h.submit(51, Priority::Background);
    assert_ne!(replacement.request_id, abandoned_id);
    let current = h.submit(52, Priority::Display);
    h.finish(&first);
    h.expect(Event::Started(52));
    h.finish(&current);
    h.expect(Event::Started(51));
    h.finish(&replacement);
    assert!(h.service.wait_idle_blocking(&AtomicBool::new(false)));
    assert!(h.events.try_recv().is_err());
    assert_eq!(retained_owner.get(), Priority::Display);
}

#[test]
fn sana_colorize_retained_priority_does_not_keep_abandoned_active_request_alive() {
    let h = Harness::new(false);
    let active = h.begin(60);
    let retained_owner = active.priority().clone();
    drop(active);
    assert!(h.boundary());
    assert!(h.service.wait_idle_blocking(&AtomicBool::new(false)));
    assert_eq!(retained_owner.get(), Priority::Background);
    assert!(h.events.try_recv().is_err());
}

#[test]
fn sana_colorize_owner_demotion_does_not_preempt_running_inference() {
    let h = Harness::new(false);
    let active = h.submit(70, Priority::Display);
    h.expect(loaded());
    h.expect(Event::Started(70));
    let next = h.submit(71, Priority::Display);
    active.priority().set(Priority::Background);
    assert!(!h.boundary());
    assert!(matches!(active.state(), TicketState::Waiting));
    assert!(h.events.try_recv().is_err());
    h.finish(&active);
    h.expect(Event::Started(71));
    h.finish(&next);
}

#[test]
fn sana_colorize_unbound_priority_updates_before_submission_and_binds_same_owner() {
    let h = Harness::new(false);
    let first = h.begin(80);
    let owner = SubscriptionPriority::from(Priority::Display);
    assert!(owner.set(Priority::Background));
    let delayed = h.submit(81, owner.clone());
    assert!(owner.ptr_eq(delayed.priority()));
    assert_eq!(delayed.priority().get(), Priority::Background);
    let current = h.submit(82, Priority::Display);
    h.finish(&first);
    h.expect(Event::Started(82));
    h.finish(&current);
    h.expect(Event::Started(81));
    h.finish(&delayed);
}
