//! Field handlers share one synthetic quiet clock on both search surfaces.
use super::*;
use crate::app::{
    AppTestEnvForTest, FavSearchPending, IndexerInit, PhysicalHistoryIntent, StartupListIntent,
    ViewerPresentation,
};
use crate::search_input_quiet::SearchInputQuietReservation;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

fn fixture(kind: Kind, pinned: bool) -> (AppTestEnvForTest, egui::Context) {
    let mut app = crate::app::setup_app_for_test();
    app.indexer_init = IndexerInit::Unavailable;
    app.settings.show_toolbar_search_container = pinned;
    app.settings.show_toolbar_search_metadata = pinned;
    let ctx = egui::Context::default();
    crate::ime_focus::install_ime_input_policy(&ctx);
    crate::ui_fonts::configure_fonts(&ctx);
    app.open_search_shortcut(&ctx, kind);
    frame(&mut app, &ctx, kind, pinned, 0.0, vec![]);
    (app, ctx)
}

fn frame(
    app: &mut App,
    ctx: &egui::Context,
    kind: Kind,
    pinned: bool,
    time: f64,
    events: Vec<egui::Event>,
) {
    ctx.begin_pass(egui::RawInput {
        time: Some(time),
        events,
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1600.0, 700.0),
        )),
        ..Default::default()
    });
    app.update_ime_state(ctx);
    ctx.root_ui(|root| {
        if pinned {
            egui::CentralPanel::default().show(root, |ui| {
                let response = app.draw_pinned_search_section(ui, kind);
                app.handle_pinned_search_actions(ctx, response.inner.actions);
                app.poll_favsearch_input_quiet(ctx);
                app.poll_global_search_debounce(ctx);
            });
        } else {
            match kind {
                Kind::Container => app.render_favsearch_bar(root),
                Kind::Metadata => app.render_global_search_bar(root),
                _ => unreachable!(),
            }
        }
    });
    app.record_search_input_focus(ctx);
    ctx.end_pass().drop_without_applying_deltas();
}

fn quiet(app: &App, kind: Kind) -> Option<SearchInputQuietReservation> {
    match kind {
        Kind::Container => app.favsearch.input_quiet,
        _ => app.global_search.input_quiet,
    }
}

fn executed(app: &App, kind: Kind) -> &str {
    match kind {
        Kind::Container => &app.favsearch.last_executed,
        _ => &app.global_search.last_executed,
    }
}

fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers,
    }
}

#[test]
fn section1032_container_metadata_burst_paste_replace_backspace_wait_once_on_both_surfaces() {
    let _input = crate::key_input::lock_test_input();
    for pinned in [false, true] {
        for kind in [Kind::Container, Kind::Metadata] {
            let (mut app, ctx) = fixture(kind, pinned);
            frame(
                &mut app,
                &ctx,
                kind,
                pinned,
                0.01,
                vec![egui::Event::Text("alpha".into())],
            );
            frame(
                &mut app,
                &ctx,
                kind,
                pinned,
                0.10,
                vec![egui::Event::Paste("beta".into())],
            );
            frame(
                &mut app,
                &ctx,
                kind,
                pinned,
                0.20,
                vec![
                    key(egui::Key::A, egui::Modifiers::COMMAND),
                    egui::Event::Text("finalx".into()),
                ],
            );
            frame(
                &mut app,
                &ctx,
                kind,
                pinned,
                0.25,
                vec![key(egui::Key::Backspace, egui::Modifiers::NONE)],
            );
            assert_eq!(app.search_draft(kind), "final");
            assert!(executed(&app, kind).is_empty());
            assert!(quiet(&app, kind).is_some());
            assert_eq!(app.pinned_search_state(kind), State::Running);
            frame(&mut app, &ctx, kind, pinned, 0.549, vec![]);
            assert!(executed(&app, kind).is_empty());
            frame(&mut app, &ctx, kind, pinned, 0.551, vec![]);
            assert_eq!(executed(&app, kind), "final");
            assert!(quiet(&app, kind).is_none());
            let run = app.global_search.run_sequence;
            frame(&mut app, &ctx, kind, pinned, 1.0, vec![]);
            assert_eq!(app.global_search.run_sequence, run);
        }
    }
}

#[test]
fn section1032_container_metadata_ime_commit_and_cancel_restart_full_wait() {
    let _input = crate::key_input::lock_test_input();
    for pinned in [false, true] {
        for kind in [Kind::Container, Kind::Metadata] {
            for commit in [false, true] {
                let (mut app, ctx) = fixture(kind, pinned);
                frame(
                    &mut app,
                    &ctx,
                    kind,
                    pinned,
                    0.01,
                    vec![egui::Event::Ime(egui::ImeEvent::Preedit {
                        text: "かな".into(),
                        active_range_chars: None,
                    })],
                );
                frame(
                    &mut app,
                    &ctx,
                    kind,
                    pinned,
                    1.0,
                    vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
                );
                assert!(executed(&app, kind).is_empty());
                assert!(quiet(&app, kind).is_some());
                let end = if commit {
                    egui::ImeEvent::Commit("かな".into())
                } else {
                    egui::ImeEvent::Disabled
                };
                frame(
                    &mut app,
                    &ctx,
                    kind,
                    pinned,
                    1.1,
                    vec![egui::Event::Ime(end)],
                );
                assert!(executed(&app, kind).is_empty(), "IME Enter is not submit");
                frame(&mut app, &ctx, kind, pinned, 1.399, vec![]);
                assert!(quiet(&app, kind).is_some());
                frame(&mut app, &ctx, kind, pinned, 1.401, vec![]);
                assert!(quiet(&app, kind).is_none());
                assert_eq!(executed(&app, kind), app.search_draft(kind));
            }
        }
    }
}

fn held_favorite(
    app: &mut App,
) -> (
    Arc<AtomicBool>,
    std::sync::mpsc::Sender<rusqlite::Result<crate::app::FavSearchPreparedResults>>,
) {
    let (tx, rx) = std::sync::mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    app.favsearch_pending = Some(FavSearchPending {
        cancel: cancel.clone(),
        rx,
    });
    app.favsearch.execution_status = crate::tag_view::TagViewExecutionStatus::Running;
    (cancel, tx)
}

#[test]
fn section1032_container_edit_retires_old_result_and_backtracking_resubmits_even_empty() {
    for query in ["alpha", ""] {
        let (mut app, ctx) = fixture(Kind::Container, true);
        app.favsearch.last_executed = query.into();
        app.favsearch.results_paths = vec!["retained".into()];
        let (cancel, tx) = held_favorite(&mut app);
        app.favsearch.query = "other".into();
        app.handle_pinned_search_actions(&ctx, vec![Action::Edited(Kind::Container)]);
        assert!(cancel.load(Ordering::Relaxed));
        assert!(app.favsearch_pending.is_none());
        assert!(tx.send(Err(rusqlite::Error::InvalidQuery)).is_err());
        assert_eq!(
            app.favsearch.results_paths,
            vec![std::path::PathBuf::from("retained")]
        );
        app.favsearch.query = query.into();
        app.handle_pinned_search_actions(&ctx, vec![Action::Edited(Kind::Container)]);
        assert!(app.favsearch.input_needs_search());
        assert!(app.submit_search_input(&ctx, Kind::Container, Kind::Container.input_id()));
        assert!(app.favsearch.input_quiet.is_none());
        assert_eq!(app.favsearch.last_executed, query);
        if query.is_empty() {
            assert!(app.favsearch.results_paths.is_empty());
        }
    }
}

#[test]
fn section1032_container_replacement_discards_waiting_and_started_requests() {
    for started in [false, true] {
        let (mut app, ctx) = fixture(Kind::Container, true);
        app.favsearch.query = "new".into();
        app.favsearch_input_edited(&ctx);
        let held = started.then(|| held_favorite(&mut app));
        let child = app.tmp.path().join("child");
        std::fs::create_dir_all(&child).unwrap();
        assert!(app.start_physical_history_transition(
            PhysicalHistoryIntent::Navigation {
                replay: None,
                auto_fullscreen: false
            },
            child.clone(),
            StartupListIntent::ExplicitList,
        ));
        assert!(app.favsearch.input_quiet.is_none());
        assert!(app.favsearch_pending.is_none());
        if let Some((cancel, _)) = held {
            assert!(cancel.load(Ordering::Relaxed));
            assert_eq!(
                app.favsearch.execution_status,
                crate::tag_view::TagViewExecutionStatus::Retired
            );
        }
        frame(&mut app, &ctx, Kind::Container, true, 0.5, vec![]);
        assert!(app.favsearch.last_executed.is_empty());
        app.finish_physical_navigation_for_test();
        assert_eq!(app.current_folder.as_ref(), Some(&child));
    }
}

#[test]
fn section1032_viewing_edits_preserve_requests_rows_and_drop_previous_reservation() {
    for (kind, reopening) in [Kind::Container, Kind::Metadata]
        .into_iter()
        .flat_map(|kind| [false, true].map(|reopening| (kind, reopening)))
    {
        let (mut app, ctx) = fixture(kind, true);
        *app.search_draft_mut(kind) = "draft".into();
        app.handle_pinned_search_actions(&ctx, vec![Action::Edited(kind)]);
        assert!(quiet(&app, kind).is_some());
        app.items = vec![crate::grid_item::GridItem::Image("viewed.png".into())];
        if reopening {
            app.fs_nav_after_pdf_enumerate = Some(crate::app::DeferredFsReopen {
                viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
                history_trigger: crate::app::HistoryTrigger::UserChosen,
                resume_slideshow: false,
                target: crate::app::DeferredFsTarget::None,
                resume_to_last_page: false.into(),
                from_explicit_open: true,
                preserve_after_password_prompt: true,
            });
        } else {
            app.fullscreen_idx = Some(0);
        }
        app.viewer_presentation = ViewerPresentation::DetachedWindow;
        assert!(app.tag_view_edit_waits_for_submit());
        let (cancel, _tx) = held_favorite(&mut app);
        let rows = app.items.clone();
        let run = app.global_search.run_sequence;
        *app.search_draft_mut(kind) = "unsubmitted".into();
        app.handle_pinned_search_actions(&ctx, vec![Action::Edited(kind)]);
        app.poll_favsearch_input_quiet(&ctx);
        app.poll_global_search_debounce(&ctx);
        assert!(quiet(&app, kind).is_none());
        assert!(!cancel.load(Ordering::Relaxed));
        assert_eq!(app.items, rows);
        assert_eq!(app.global_search.run_sequence, run);
        assert_eq!(app.fs_nav_after_pdf_enumerate.is_some(), reopening);
        app.fullscreen_idx = None;
        app.fs_nav_after_pdf_enumerate = None;
        frame(&mut app, &ctx, kind, true, 0.5, vec![]);
        assert!(executed(&app, kind).is_empty());
        assert_eq!(app.items, rows);
    }
}

#[test]
fn section1032_repress_all_searches_only_focuses_selects_and_preserves_owned_state() {
    for pinned in [false, true] {
        for kind in Kind::ALL {
            let mut app = crate::app::setup_app_for_test();
            app.settings.show_toolbar_search_local = pinned;
            app.settings.show_toolbar_search_container = pinned;
            app.settings.show_toolbar_search_metadata = pinned;
            app.settings.show_toolbar_search_everything = pinned;
            let ctx = egui::Context::default();
            app.ensure_search_session(kind);
            *app.search_draft_mut(kind) = "keep draft".into();
            app.favsearch.nav_stack = vec!["child".into()];
            app.favsearch.results_paths = vec!["result".into()];
            app.favsearch.input_quiet = Some(SearchInputQuietReservation::arm(Duration::ZERO));
            app.global_search.input_quiet = Some(SearchInputQuietReservation::arm(Duration::ZERO));
            let sequence = app.quick_folder_switch_sequence;
            let run = app.global_search.run_sequence;
            app.open_search_shortcut(&ctx, kind);
            assert!(app.edit_owner(kind));
            assert_eq!(app.search_draft(kind), "keep draft");
            assert_eq!(app.quick_folder_switch_sequence, sequence);
            assert_eq!(app.global_search.run_sequence, run);
            assert_eq!(
                app.favsearch.nav_stack,
                vec![std::path::PathBuf::from("child")]
            );
            assert_eq!(
                app.favsearch.results_paths,
                vec![std::path::PathBuf::from("result")]
            );
            assert!(app.favsearch.input_quiet.is_some());
            assert!(app.global_search.input_quiet.is_some());
            assert!(crate::search_request::select_all_pending_for_test(
                &ctx,
                if pinned {
                    kind.input_id()
                } else {
                    kind.temporary_id()
                }
            ));
        }
    }
    let mut app = crate::app::setup_app_for_test();
    let ctx = egui::Context::default();
    app.tag_view.active = true;
    app.tag_view.query = "#kept".into();
    app.tag_view.input_quiet = Some(SearchInputQuietReservation::arm(Duration::ZERO));
    let run = app.tag_view.run;
    app.open_tag_search_shortcut(&ctx);
    assert!(app.tag_view.active);
    assert_eq!(app.tag_view.run, run);
    assert!(app.tag_view.input_quiet.is_some());
    assert!(crate::search_request::select_all_pending_for_test(
        &ctx,
        App::tag_search_input_id()
    ));
}

#[test]
fn section1032_container_noop_submit_consumes_wait_and_automatic_refresh_preserves_it() {
    let (mut app, ctx) = fixture(Kind::Container, true);
    app.favsearch.last_executed = "executed".into();
    app.favsearch.execution_status = crate::tag_view::TagViewExecutionStatus::Adopted;
    app.favsearch.query = "draft".into();
    app.favsearch_input_edited(&ctx);
    app.favsearch.query = "executed".into();
    app.favsearch_input_edited(&ctx);
    assert!(app.submit_search_input(&ctx, Kind::Container, Kind::Container.input_id()));
    assert!(app.favsearch.input_quiet.is_none());
    assert_eq!(
        app.favsearch.execution_status,
        crate::tag_view::TagViewExecutionStatus::Adopted
    );
    app.favsearch.query = "draft".into();
    app.favsearch_input_edited(&ctx);
    let reservation = app.favsearch.input_quiet;
    app.refresh_executed_favsearch();
    assert_eq!(app.favsearch.last_executed, "executed");
    assert_eq!(app.favsearch.query, "draft");
    assert_eq!(app.favsearch.input_quiet, reservation);
    app.execute_favsearch(); // Manual refresh is an explicit draft submission.
    assert_eq!(app.favsearch.last_executed, "draft");
    assert!(app.favsearch.input_quiet.is_none());
}

#[test]
fn section1032_container_close_switch_and_inactive_poll_discard_wait() {
    for action in ["close", "switch", "inactive"] {
        let (mut app, ctx) = fixture(Kind::Container, true);
        app.favsearch.query = "pending draft".into();
        app.favsearch_input_edited(&ctx);
        match action {
            "close" => app.close_favsearch(),
            "switch" => app.open_global_search(),
            _ => {
                app.favsearch.active = false;
                app.poll_favsearch_input_quiet(&ctx);
            }
        }
        assert!(app.favsearch.input_quiet.is_none(), "{action}");
        app.poll_favsearch_input_quiet(&ctx);
        assert!(app.favsearch_pending.is_none());
    }
}

#[test]
fn section1032_temporary_edit_at_deadline_runs_after_toolbar_without_old_word_execution() {
    let _input = crate::key_input::lock_test_input();
    for kind in [Kind::Container, Kind::Metadata] {
        let (mut app, ctx) = fixture(kind, false);
        frame(
            &mut app,
            &ctx,
            kind,
            false,
            0.01,
            vec![egui::Event::Text("old".into())],
        );
        let run = app.global_search.run_sequence;
        ctx.begin_pass(egui::RawInput {
            time: Some(0.311),
            events: vec![egui::Event::Text("new".into())],
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1600.0, 700.0),
            )),
            ..Default::default()
        });
        app.update_ime_state(&ctx);
        ctx.root_ui(|root| {
            let _ = app.render_toolbar(root);
            match kind {
                Kind::Container => app.render_favsearch_bar(root),
                _ => app.render_global_search_bar(root),
            }
        });
        ctx.end_pass().drop_without_applying_deltas();
        assert_eq!(app.search_draft(kind), "oldnew");
        assert!(executed(&app, kind).is_empty());
        // A metadata edit retires the old stream/prepare identity immediately.
        // An erroneous pre-edit toolbar execution would advance it a second time.
        let edited_run = if kind == Kind::Metadata {
            run.wrapping_add(1)
        } else {
            run
        };
        assert_eq!(app.global_search.run_sequence, edited_run);
        assert!(app.global_search.pending.is_none());
        assert!(quiet(&app, kind).is_some());
        frame(&mut app, &ctx, kind, false, 0.612, vec![]);
        assert_eq!(executed(&app, kind), "oldnew");
        assert_eq!(
            app.global_search.run_sequence,
            if kind == Kind::Metadata {
                edited_run.wrapping_add(1)
            } else {
                edited_run
            }
        );
    }
}

#[test]
fn section1032_container_child_back_discards_draft_reservation_before_deadline() {
    let (mut app, ctx) = fixture(Kind::Container, true);
    let parent = app.tmp.path().join("parent");
    let child = parent.join("child");
    std::fs::create_dir_all(&child).unwrap();
    app.current_folder = Some(child.clone());
    app.favsearch.nav_stack = vec![parent.clone(), child];
    app.favsearch.query = "unsubmitted".into();
    app.favsearch_input_edited(&ctx);
    app.favsearch_back();
    assert!(app.favsearch.input_quiet.is_none());
    frame(&mut app, &ctx, Kind::Container, true, 0.5, vec![]);
    app.finish_physical_navigation_for_test();
    assert_eq!(app.current_folder.as_ref(), Some(&parent));
    assert!(app.favsearch.last_executed.is_empty());
}

#[test]
fn section1032_escape_at_deadline_discards_without_starting_on_both_surfaces() {
    let _input = crate::key_input::lock_test_input();
    for pinned in [false, true] {
        for kind in [Kind::Container, Kind::Metadata] {
            let (mut app, ctx) = fixture(kind, pinned);
            frame(
                &mut app,
                &ctx,
                kind,
                pinned,
                0.01,
                vec![egui::Event::Text("cancelled".into())],
            );
            let run = app.global_search.run_sequence;
            ctx.begin_pass(egui::RawInput {
                time: Some(0.5),
                events: vec![key(egui::Key::Escape, egui::Modifiers::NONE)],
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1600.0, 700.0),
                )),
                ..Default::default()
            });
            app.update_ime_state(&ctx);
            let owner = app.capture_search_escape_input(&ctx);
            ctx.root_ui(|root| {
                let _ = app.render_toolbar(root);
                match kind {
                    Kind::Container => app.render_favsearch_bar(root),
                    _ => app.render_global_search_bar(root),
                }
            });
            assert!(executed(&app, kind).is_empty());
            assert_eq!(app.global_search.run_sequence, run);
            app.route_search_escape(&ctx, owner, &mut super::EscapeClaim::default());
            ctx.end_pass().drop_without_applying_deltas();
            assert!(quiet(&app, kind).is_none());
            assert!(!app.edit_owner(kind));
        }
    }
}

#[test]
fn section1032_container_backtracking_wait_cannot_snapshot_retired_request_as_displayed_rows() {
    let (mut app, ctx) = fixture(Kind::Container, true);
    app.favsearch.last_executed = "requested A".into();
    let (_cancel, _tx) = held_favorite(&mut app);
    app.favsearch.query = "draft B".into();
    app.favsearch_input_edited(&ctx);
    app.favsearch.query = "requested A".into();
    app.favsearch_input_edited(&ctx);
    assert!(app.favsearch_pending.is_none());
    assert_eq!(app.favsearch.query, app.favsearch.last_executed);
    assert_eq!(
        app.snapshot_button_disabled_reason(),
        Some("検索結果の確定後にお試しください (Ctrl+S)")
    );
}
