use super::*;
use crate::ui_fullscreen::page_turn_submission_tests::{draw_current, frame, ready_app};

fn draw(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) -> SubmittedUnitReceipt {
    let (composition, sources) = draw_current(app, ui, ctx);
    app.emit_fs_page_turn_ready_for_display_unit(
        ctx,
        &composition,
        FsPageTurnDecision::normal(),
        &sources,
    );
    let FsDisplayUnitSubmission::Paged(receipt) = sources.submission else {
        panic!("paged output")
    };
    receipt
}

#[test]
fn display_mirror_1039_offered_turning_and_disabled_completing_use_existing_cancellation() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    for stage in 0..3 {
        let ctx = egui::Context::default();
        install(&ctx);
        let clock = super::clock_tests::TestClock::at(Instant::now());
        let mut app = ready_app(&ctx, SpreadMode::Single);
        app.settings.page_turn_animation_enabled = true;
        app.settings.page_turn_animation_duration_ms = 600;
        app.thumbnails = (0..4).map(|_| ThumbnailState::Pending).collect();
        frame(&ctx, |ui, ctx| {
            draw(&mut app, ui, ctx);
        });
        frame(&ctx, |_, ctx| {
            let operation = ViewerOperationId::Pad {
                batch: next_operation_batch(),
                ordinal: 0,
            };
            app.page_turn_external_operation(
                ctx,
                operation,
                OperationPhase::Press,
                "display-mirror-1039",
            );
            app.handle_fs_navigation_with_operation(
                ctx,
                false,
                false,
                None,
                None,
                None,
                FsPageNav::Delta(1),
                None,
                0,
                Some(operation),
            );
            assert!(matches!(
                app.page_turn_presentation.state,
                PresentationState::Offered { .. }
            ));
        });
        if stage > 0 {
            frame(&ctx, |ui, ctx| {
                assert!(draw(&mut app, ui, ctx).curl);
            });
            assert!(matches!(
                app.page_turn_presentation.state,
                PresentationState::Turning { .. }
            ));
        }
        if stage == 2 {
            // Use the real settings boundary: it cancels the turn, clears old
            // pending receipts and gives completion fresh acceptance evidence.
            let style = app.settings.page_turn_animation_style;
            app.adopt_page_turn_animation_settings(false, 600, style);
            assert!(matches!(
                app.page_turn_presentation.state,
                PresentationState::Completing { .. }
            ));
        }
        app.display_mirror.0 = true;
        assert!(!app.page_turn_allowed_with_display_mirror());
        assert!(!app.page_turn_view_eligible(1));
        assert!(app.page_turn_held_resource(1).is_none());
        frame(&ctx, |ui, ctx| {
            if stage == 2 {
                check_disabled_completion_mirror_round_trip(&mut app, ui, ctx);
            } else {
                assert!(!draw(&mut app, ui, ctx).curl);
                assert!(
                    app.fullscreen_page_layout
                        .single_page()
                        .unwrap()
                        .transform
                        .mirror_x
                );
            }
        });
        frame(&ctx, |ui, ctx| {
            app.begin_page_turn_viewer_frame(ctx, false);
            assert!(!draw(&mut app, ui, ctx).curl);
        });
        assert!(!matches!(
            app.page_turn_presentation.state,
            PresentationState::Turning { .. } | PresentationState::Offered { .. }
        ));
        drop(clock);
    }
}

/// Exercise the exact prepared-page adoption and flat-output publication boundaries.
/// draw_current additionally polls ordinary producers and may retire a completion
/// whose source changed. The ON -> OFF sequence must be tested before those later
/// lifecycle boundaries can erase the held view that is under test.
fn check_disabled_completion_mirror_round_trip(
    app: &mut App,
    ui: &mut egui::Ui,
    ctx: &egui::Context,
) {
    assert!(!app.settings.page_turn_animation_enabled);
    let (pages, white) = match &app.page_turn_presentation.state {
        PresentationState::Completing {
            incoming,
            completion: FlatCompletion::NeedFlat,
            ..
        } => {
            assert!(
                !incoming.evidence.was_accepted(),
                "settings cancelled the old acceptance"
            );
            (incoming.pages.clone(), incoming.white)
        }
        _ => panic!("real settings cancellation requires an unsubmitted canonical flat"),
    };
    let ordinary: Vec<_> = pages
        .into_iter()
        .map(|mut page| {
            // Same accepted source, current frame's paint owner and effective view.
            // Material/source changes are independent completion cancellation cases.
            page.painter = ui.painter().with_clip_rect(page.painter.clip_rect());
            page.transform = page
                .transform
                .with_display_mirror(app.display_mirror_effective_for_view());
            page.live = false; // Ordinary animation-OFF pages are not curl candidates.
            app.page_turn_bind_prepared(page)
        })
        .collect();
    assert!(ordinary.iter().all(|page| page.transform.mirror_x));
    let on_receipt = app
        .submit_paged_display_unit(ctx, &ordinary, white)
        .unwrap();
    assert!(!on_receipt.curl);
    assert!(
        !on_receipt.was_accepted(),
        "the callback has not adopted output yet"
    );
    let held = match &app.page_turn_presentation.state {
        PresentationState::Completing {
            incoming,
            completion: FlatCompletion::Submitted(_),
            ..
        } => {
            assert!(
                incoming.pages.iter().all(|page| page.transform.mirror_x),
                "the normal ON flat replaced completion's incoming geometry"
            );
            incoming.pages.clone()
        }
        _ => panic!("the flat is recorded before output adoption and continuation retirement"),
    };

    app.display_mirror.0 = false;
    assert!(app.page_turn_allowed_with_display_mirror());
    let off: Vec<_> = held
        .into_iter()
        .map(|old| {
            assert!(
                app.page_turn_held_resource(old.occurrence.idx).is_some(),
                "the settings-OFF Completing material reaches held lookup"
            );
            // Positive control: all other gates, including binding, crop, clip,
            // source and prepare policy, admit the same held view.
            assert!(app.page_turn_prepared_held_page(&old).is_some());
            let current = PreparedPagedPage {
                transform: old
                    .transform
                    .with_display_mirror(app.display_mirror_effective_for_view()),
                ..old.clone()
            };
            assert!(!same_page_turn_view(&old.transform, &current.transform));
            // This calls the real prepare and bind consumers. Removing mirror_x
            // from same_page_turn_view revives the ON transform and fails here.
            assert!(app.page_turn_prepared_held_page(&current).is_none());
            let rebound = app.page_turn_bind_prepared(current);
            assert!(!rebound.transform.mirror_x);
            rebound
        })
        .collect();
    let off_receipt = app.submit_paged_display_unit(ctx, &off, white).unwrap();
    assert!(!off_receipt.curl);
    assert!(
        matches!(&app.page_turn_presentation.state, PresentationState::Completing { incoming, .. } if incoming.pages.iter().all(|page| !page.transform.mirror_x))
    );
}
